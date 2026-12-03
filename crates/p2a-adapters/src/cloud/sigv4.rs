//! Minimal pure-Rust AWS Signature V4 signing & standard credential-chain resolution
//! (`aws-live` opt-in feature, zero C/OpenSSL/NASM deps).
//!
//! Resolves credentials from environment variables (`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`,
//! `AWS_SESSION_TOKEN`) or standard `~/.aws/credentials` `[profile]` sections without EVER
//! storing static credentials in the repository or SQLite database.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_ports::{PortError, SecretString};
use sha2::{Digest, Sha256};

#[derive(Clone)]
pub struct AwsCredentials {
    pub access_key_id: String,
    pub secret_access_key: SecretString,
    pub session_token: Option<SecretString>,
}

impl std::fmt::Debug for AwsCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AwsCredentials")
            .field("access_key_id", &"[REDACTED_KEY_ID]")
            .field("has_session_token", &self.session_token.is_some())
            .finish()
    }
}

/// Resolves AWS credentials from env vars or `~/.aws/credentials` for `profile`.
pub fn resolve_aws_credentials(profile: Option<&str>) -> Result<AwsCredentials, PortError> {
    if profile.is_none() {
        if let (Ok(ak), Ok(sk)) = (
            std::env::var("AWS_ACCESS_KEY_ID"),
            std::env::var("AWS_SECRET_ACCESS_KEY"),
        ) {
            if !ak.trim().is_empty() && !sk.trim().is_empty() {
                let st = std::env::var("AWS_SESSION_TOKEN")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(SecretString::new);
                return Ok(AwsCredentials {
                    access_key_id: ak.trim().to_string(),
                    secret_access_key: SecretString::new(sk.trim()),
                    session_token: st,
                });
            }
        }
    }

    let env_profile = std::env::var("AWS_PROFILE")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let target_profile = profile
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(env_profile.as_deref())
        .unwrap_or("default");

    let creds_path = std::env::var("AWS_SHARED_CREDENTIALS_FILE")
        .map(PathBuf::from)
        .ok()
        .or_else(|| {
            std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .ok()
                .map(|h| PathBuf::from(h).join(".aws").join("credentials"))
        });

    if let Some(path) = creds_path {
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Some(found) = parse_ini_profile(&raw, target_profile) {
                return Ok(found);
            }
        }
    }

    Err(PortError::not_configured(format!(
        "AWS credentials not found in environment or ~/.aws/credentials for profile '{target_profile}'"
    )))
}

fn parse_ini_profile(raw: &str, profile: &str) -> Option<AwsCredentials> {
    let mut in_section = false;
    let mut ak: Option<String> = None;
    let mut sk: Option<String> = None;
    let mut st: Option<String> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(sec) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            in_section = sec.trim() == profile;
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let val = v.trim().to_string();
            match k.trim().to_ascii_lowercase().as_str() {
                "aws_access_key_id" => ak = Some(val),
                "aws_secret_access_key" => sk = Some(val),
                "aws_session_token" => st = Some(val),
                _ => {}
            }
        }
    }

    match (ak, sk) {
        (Some(a), Some(s)) if !a.is_empty() && !s.is_empty() => Some(AwsCredentials {
            access_key_id: a,
            secret_access_key: SecretString::new(s),
            session_token: st.filter(|v| !v.is_empty()).map(SecretString::new),
        }),
        _ => None,
    }
}

/// Computes AWS SigV4 `Authorization`, `x-amz-date`, and `x-amz-content-sha256` headers.
#[allow(clippy::too_many_arguments)]
pub fn sign_aws_request(
    creds: &AwsCredentials,
    service: &str,
    region: &str,
    method: &str,
    host: &str,
    canonical_uri: &str,
    canonical_query: &str,
    payload: &[u8],
) -> Vec<(String, String)> {
    let (amz_date, date_stamp) = utc_amz_timestamps();
    let payload_hash = sha256_hex(payload);

    let mut signed_headers_list = vec!["host", "x-amz-content-sha256", "x-amz-date"];
    let mut canonical_headers =
        format!("host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n");
    if let Some(ref st) = creds.session_token {
        canonical_headers.push_str(&format!("x-amz-security-token:{}\n", st.expose_secret()));
        signed_headers_list.push("x-amz-security-token");
    }
    let signed_headers = signed_headers_list.join(";");

    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let credential_scope = format!("{date_stamp}/{region}/{service}/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_date = hmac_sha256(
        format!("AWS4{}", creds.secret_access_key.expose_secret()).as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
        creds.access_key_id
    );

    let mut headers = vec![
        ("Authorization".to_string(), auth),
        ("x-amz-date".to_string(), amz_date),
        ("x-amz-content-sha256".to_string(), payload_hash),
    ];
    if let Some(ref st) = creds.session_token {
        headers.push((
            "x-amz-security-token".to_string(),
            st.expose_secret().to_string(),
        ));
    }
    headers
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        let mut h = Sha256::new();
        h.update(key);
        let d = h.finalize();
        k[..32].copy_from_slice(&d);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let digest = outer.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn utc_amz_timestamps() -> (String, String) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    // Civil date from Unix epoch days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    let date_stamp = format!("{year:04}{m:02}{d:02}");
    let amz_date = format!("{date_stamp}T{hour:02}{min:02}{sec:02}Z");
    (amz_date, date_stamp)
}
