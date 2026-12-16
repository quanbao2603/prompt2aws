//! Minimal pure-Rust AWS Signature V4 signing & standard credential-chain resolution
//! (`aws-live` / `bedrock` opt-in features, zero C/OpenSSL/NASM deps).
//!
//! Resolves credentials from environment variables (`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`,
//! `AWS_SESSION_TOKEN`) or standard `~/.aws/credentials` `[profile]` sections without EVER
//! storing static credentials in the repository or SQLite database.

#[cfg(any(feature = "aws-live", feature = "bedrock"))]
use std::fs;
#[cfg(any(feature = "aws-live", feature = "bedrock"))]
use std::path::PathBuf;
#[cfg(any(feature = "aws-live", feature = "bedrock"))]
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(any(feature = "aws-live", feature = "bedrock"))]
use p2a_ports::{port_error_codes, PortError, PortErrorCategory, SecretString};
#[cfg(any(feature = "aws-live", feature = "bedrock"))]
use p2a_security::hmac_sha256;
#[cfg(any(feature = "aws-live", feature = "bedrock"))]
use sha2::{Digest, Sha256};

#[cfg(any(feature = "aws-live", feature = "bedrock"))]
#[derive(Clone)]
pub struct AwsCredentials {
    pub access_key_id: String,
    pub secret_access_key: SecretString,
    pub session_token: Option<SecretString>,
}

#[cfg(any(feature = "aws-live", feature = "bedrock"))]
impl std::fmt::Debug for AwsCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AwsCredentials")
            .field("access_key_id", &"[REDACTED_KEY_ID]")
            .field("has_session_token", &self.session_token.is_some())
            .finish()
    }
}

/// Canonical HTTP request fields signed by [`sign_aws_request`].
#[cfg(any(feature = "aws-live", feature = "bedrock"))]
#[derive(Debug, Clone, Copy)]
pub struct SigV4Request<'a> {
    pub service: &'a str,
    pub region: &'a str,
    pub method: &'a str,
    pub host: &'a str,
    pub canonical_uri: &'a str,
    pub canonical_query: &'a str,
    pub payload: &'a [u8],
}

/// Returns `true` when `name` is a safe AWS CLI/INI profile identifier
/// (`[A-Za-z0-9_.-]{1,64}`, rejecting `..`, path separators, whitespace, and control chars).
pub fn is_valid_aws_profile_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// Pure INI parser returning deduplicated, order-preserved valid profile names
/// from `[section]` headers without ever inspecting or returning secret values.
pub fn list_aws_credential_profile_names_from_ini(raw: &str) -> Vec<String> {
    let clean = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let mut names = Vec::new();
    for line in clean.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(sec) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let candidate = sec.trim();
            if is_valid_aws_profile_name(candidate) && !names.iter().any(|n| n == candidate) {
                names.push(candidate.to_string());
            }
        }
    }
    names
}

/// Resolves AWS credentials from env vars or `~/.aws/credentials` for `profile`.
#[cfg(any(feature = "aws-live", feature = "bedrock"))]
pub fn resolve_aws_credentials(profile: Option<&str>) -> Result<AwsCredentials, PortError> {
    if let Some(explicit) = profile {
        if !is_valid_aws_profile_name(explicit) {
            return Err(PortError::invalid_input(
                "invalid AWS profile name; expected [A-Za-z0-9_.-]{1,64} without '..'",
            ));
        }
    }

    if profile.is_none() {
        if let (Ok(ak), Ok(sk)) = (
            std::env::var("AWS_ACCESS_KEY_ID"),
            std::env::var("AWS_SECRET_ACCESS_KEY"),
        ) {
            if !ak.trim().is_empty() && !sk.trim().is_empty() {
                let st = std::env::var("AWS_SESSION_TOKEN")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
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
    if profile.is_none() {
        if let Some(ref ep) = env_profile {
            if !is_valid_aws_profile_name(ep) {
                return Err(PortError::invalid_input(
                    "invalid AWS_PROFILE name; expected [A-Za-z0-9_.-]{1,64} without '..'",
                ));
            }
        }
    }
    let target_profile = profile.or(env_profile.as_deref()).unwrap_or("default");

    let creds_path = std::env::var("AWS_SHARED_CREDENTIALS_FILE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|h| PathBuf::from(h).join(".aws").join("credentials"))
        });

    let Some(path) = creds_path else {
        return Err(PortError::not_configured(format!(
            "AWS credentials not found in environment or ~/.aws/credentials for profile '{target_profile}'"
        )));
    };

    let meta = fs::metadata(&path).map_err(|e| map_cred_io_error(&e, target_profile))?;
    if meta.is_dir() {
        return Err(PortError::not_configured(
            "AWS_SHARED_CREDENTIALS_FILE points to a directory; expected an INI credentials file",
        ));
    }

    let raw = fs::read_to_string(&path).map_err(|e| map_cred_io_error(&e, target_profile))?;
    if let Some(found) = parse_ini_profile(&raw, target_profile) {
        return Ok(found);
    }

    if !is_valid_ini_document(&raw) {
        return Err(PortError::invalid_input(
            "AWS credentials file is not a valid INI document",
        ));
    }

    Err(PortError::not_configured(format!(
        "AWS credentials not found in credentials file for profile '{target_profile}'"
    )))
}

#[cfg(any(feature = "aws-live", feature = "bedrock"))]
fn map_cred_io_error(err: &std::io::Error, target_profile: &str) -> PortError {
    match err.kind() {
        std::io::ErrorKind::NotFound => PortError::not_found(format!(
            "AWS credentials file not found for profile '{target_profile}'"
        )),
        std::io::ErrorKind::PermissionDenied => {
            PortError::policy_denied("permission denied reading AWS credentials file")
        }
        kind => PortError::not_configured(format!("unable to read AWS credentials file ({kind})")),
    }
}

#[cfg(any(feature = "aws-live", feature = "bedrock"))]
fn is_valid_ini_document(raw: &str) -> bool {
    let clean = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let mut seen_section = false;
    for line in clean.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') {
            if trimmed.ends_with(']') {
                seen_section = true;
                continue;
            }
            return false;
        }
        if !seen_section || !trimmed.contains('=') {
            return false;
        }
    }
    true
}

/// Async-safe credential resolution offloading `~/.aws/credentials` file I/O to Tokio's
/// blocking thread pool so async worker threads are never blocked (`P1-6`).
#[cfg(any(feature = "aws-live", feature = "bedrock"))]
pub async fn resolve_aws_credentials_async(
    profile: Option<String>,
) -> Result<AwsCredentials, PortError> {
    tokio::task::spawn_blocking(move || resolve_aws_credentials(profile.as_deref()))
        .await
        .map_err(|err| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("blocking AWS credential resolution task failed: {err}"),
                false,
            )
        })?
}

/// Pure INI parser extracting credentials for `profile` from standard AWS INI contents.
#[cfg(any(feature = "aws-live", feature = "bedrock"))]
pub fn parse_ini_profile(raw: &str, profile: &str) -> Option<AwsCredentials> {
    if !is_valid_aws_profile_name(profile) {
        return None;
    }
    let clean = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let mut in_section = false;
    let mut ak: Option<String> = None;
    let mut sk: Option<String> = None;
    let mut st: Option<String> = None;

    for line in clean.lines() {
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

/// Computes AWS SigV4 `Authorization`, `x-amz-date`, `x-amz-content-sha256`,
/// and (when `session_token` is present) `x-amz-security-token` headers.
#[cfg(any(feature = "aws-live", feature = "bedrock"))]
pub fn sign_aws_request(creds: &AwsCredentials, req: &SigV4Request<'_>) -> Vec<(String, String)> {
    let (amz_date, date_stamp) = utc_amz_timestamps();
    sign_aws_request_with_timestamps(creds, req, &amz_date, &date_stamp)
}

#[cfg(any(feature = "aws-live", feature = "bedrock"))]
pub(crate) fn sign_aws_request_with_timestamps(
    creds: &AwsCredentials,
    req: &SigV4Request<'_>,
    amz_date: &str,
    date_stamp: &str,
) -> Vec<(String, String)> {
    let payload_hash = sha256_hex(req.payload);
    let session_token = creds
        .session_token
        .as_ref()
        .map(|s| s.expose_secret().trim())
        .filter(|s| !s.is_empty());

    let mut signed_headers_list = vec!["host", "x-amz-content-sha256", "x-amz-date"];
    let mut canonical_headers = format!(
        "host:{}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n",
        req.host
    );
    if let Some(st) = session_token {
        canonical_headers.push_str(&format!("x-amz-security-token:{st}\n"));
        signed_headers_list.push("x-amz-security-token");
    }
    let signed_headers = signed_headers_list.join(";");

    let canonical_request = format!(
        "{}\n{}\n{}\n{canonical_headers}\n{signed_headers}\n{payload_hash}",
        req.method, req.canonical_uri, req.canonical_query
    );
    let credential_scope = format!("{date_stamp}/{}/{}/aws4_request", req.region, req.service);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_date = hmac_sha256(
        format!("AWS4{}", creds.secret_access_key.expose_secret()).as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, req.region.as_bytes());
    let k_service = hmac_sha256(&k_region, req.service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
        creds.access_key_id
    );

    let mut headers = vec![
        ("Authorization".to_string(), auth),
        ("x-amz-date".to_string(), amz_date.to_string()),
        ("x-amz-content-sha256".to_string(), payload_hash),
    ];
    if let Some(st) = session_token {
        headers.push(("x-amz-security-token".to_string(), st.to_string()));
    }
    headers
}

#[cfg(any(feature = "aws-live", feature = "bedrock"))]
fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

#[cfg(any(feature = "aws-live", feature = "bedrock"))]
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

#[cfg(all(test, any(feature = "aws-live", feature = "bedrock")))]
#[path = "aws_sigv4_tests.rs"]
mod aws_sigv4_tests;
