#![cfg(test)]

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use p2a_ports::{PortErrorCategory, SecretString};
use p2a_security::hmac_sha256;
use sha2::{Digest, Sha256};

use super::{
    is_valid_aws_profile_name, list_aws_credential_profile_names_from_ini, map_cred_io_error,
    parse_ini_profile, resolve_aws_credentials, sign_aws_request_with_timestamps, AwsCredentials,
    SigV4Request,
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

const DUMMY_AK: &str = "AKIAIOSFODNN7EXAMPLE";
const DUMMY_SK: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
const DUMMY_ST: &str = "FwoGZXIvYXdzEBYaDExampleSessionToken";

struct EnvGuard {
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl EnvGuard {
    fn clear_aws_env() -> Self {
        let keys = [
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
            "AWS_SESSION_TOKEN",
            "AWS_PROFILE",
            "AWS_SHARED_CREDENTIALS_FILE",
            "HOME",
            "USERPROFILE",
        ];
        let mut saved = Vec::with_capacity(keys.len());
        for k in keys {
            saved.push((k, std::env::var_os(k)));
            std::env::remove_var(k);
        }
        Self { saved }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (k, val) in self.saved.drain(..) {
            match val {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
}

fn make_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "p2a_sigv4_test_{label}_{}_{}",
        std::process::id(),
        {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        }
    ));
    let _ = fs::create_dir_all(&dir);
    dir
}

#[test]
fn profile_name_validation_rejects_traversal_whitespace_and_control_chars() {
    assert!(is_valid_aws_profile_name("default"));
    assert!(is_valid_aws_profile_name("p2a-readonly"));
    assert!(is_valid_aws_profile_name("Team_01.prod-us"));
    assert!(is_valid_aws_profile_name(&"a".repeat(64)));

    for bad in [
        "",
        "..",
        "a..b",
        "foo/bar",
        r"foo\bar",
        "foo bar",
        " p2a-readonly",
        "p2a-readonly ",
        "p2a\nreadonly",
        "p2a\0readonly",
        &"a".repeat(65),
    ] {
        assert!(!is_valid_aws_profile_name(bad), "should reject {bad:?}");
    }
}

#[test]
fn list_and_parse_ini_handles_bom_duplicates_whitespace_and_invalid_sections() {
    let ini = format!(
        "\u{FEFF}# leading comment\n\
         ; semicolon comment\n\
         [default]\n\
         aws_access_key_id = {DUMMY_AK}\n\
         aws_secret_access_key = {DUMMY_SK}\n\
         \n\
         [bad profile]\n\
         aws_access_key_id = AKIA0000000000000000\n\
         aws_secret_access_key = ignored\n\
         \n\
         [ p2a-readonly ]\n\
         aws_access_key_id = AKIA1111111111111111\n\
         aws_secret_access_key = first-secret\n\
         \n\
         [p2a-readonly]\n\
         aws_access_key_id = {DUMMY_AK}\n\
         aws_secret_access_key = {DUMMY_SK}\n\
         aws_session_token = {DUMMY_ST}\n\
         \n\
         [../escape]\n\
         aws_access_key_id = AKIA2222222222222222\n"
    );

    let names = list_aws_credential_profile_names_from_ini(&ini);
    assert_eq!(names, vec!["default", "p2a-readonly"]);

    let creds_opt = parse_ini_profile(&ini, "p2a-readonly");
    assert!(creds_opt.is_some(), "expected p2a-readonly credentials");
    if let Some(creds) = creds_opt {
        assert_eq!(creds.access_key_id, DUMMY_AK);
        assert_eq!(creds.secret_access_key.expose_secret(), DUMMY_SK);
        assert_eq!(
            creds.session_token.as_ref().map(|s| s.expose_secret()),
            Some(DUMMY_ST)
        );
    }
    assert!(parse_ini_profile(&ini, "bad profile").is_none());
    assert!(parse_ini_profile(&ini, "../escape").is_none());
}

#[test]
fn debug_and_errors_never_leak_secrets() {
    let creds = AwsCredentials {
        access_key_id: DUMMY_AK.to_string(),
        secret_access_key: SecretString::new(DUMMY_SK),
        session_token: Some(SecretString::new(DUMMY_ST)),
    };
    let dbg = format!("{creds:?}");
    assert!(!dbg.contains(DUMMY_AK));
    assert!(!dbg.contains(DUMMY_SK));
    assert!(!dbg.contains(DUMMY_ST));
    assert!(dbg.contains("[REDACTED_KEY_ID]"));
}

#[test]
fn resolve_credentials_handles_dir_missing_invalid_ini_permission_and_windows_userprofile() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _guard = EnvGuard::clear_aws_env();
    let root = make_temp_dir("resolve");

    // 1. Invalid explicit profile rejected immediately
    let invalid_prof = resolve_aws_credentials(Some("bad profile"));
    assert_eq!(
        invalid_prof.as_ref().err().map(|e| e.category),
        Some(PortErrorCategory::InvalidInput)
    );

    // 2. Directory instead of INI file returns explicit NotConfigured message
    std::env::set_var("AWS_SHARED_CREDENTIALS_FILE", &root);
    let dir_res = resolve_aws_credentials(Some("p2a-readonly"));
    assert!(dir_res.is_err(), "expected directory error");
    if let Err(dir_err) = dir_res {
        assert_eq!(dir_err.category, PortErrorCategory::NotConfigured);
        assert!(dir_err
            .message
            .contains("AWS_SHARED_CREDENTIALS_FILE points to a directory"));
    }

    // 3. Missing file -> NotFound
    let missing = root.join("missing_credentials");
    std::env::set_var("AWS_SHARED_CREDENTIALS_FILE", &missing);
    let not_found_err = resolve_aws_credentials(Some("p2a-readonly"));
    assert_eq!(
        not_found_err.as_ref().err().map(|e| e.category),
        Some(PortErrorCategory::NotFound)
    );

    // 4. Invalid INI (e.g. raw CSV) -> InvalidInput without leaking dummy key/secret
    let csv_like = root.join("bad.csv");
    let csv_body = format!("Access key ID,Secret access key\n{DUMMY_AK},{DUMMY_SK}\n");
    assert!(fs::write(&csv_like, csv_body).is_ok());
    std::env::set_var("AWS_SHARED_CREDENTIALS_FILE", &csv_like);
    let ini_res = resolve_aws_credentials(Some("p2a-readonly"));
    assert!(ini_res.is_err(), "expected invalid INI error");
    if let Err(ini_err) = ini_res {
        assert_eq!(ini_err.category, PortErrorCategory::InvalidInput);
        assert!(!ini_err.message.contains(DUMMY_AK));
        assert!(!ini_err.message.contains(DUMMY_SK));
    }

    // 5. PermissionDenied mapping check
    let perm_err = map_cred_io_error(
        &io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        "p2a-readonly",
    );
    assert_eq!(perm_err.category, PortErrorCategory::PolicyDenied);

    // 6. Windows USERPROFILE fallback path (`%USERPROFILE%\.aws\credentials`)
    std::env::remove_var("AWS_SHARED_CREDENTIALS_FILE");
    let aws_dir = root.join(".aws");
    assert!(fs::create_dir_all(&aws_dir).is_ok());
    let creds_file = aws_dir.join("credentials");
    let ini_body = format!(
        "[p2a-readonly]\naws_access_key_id = {DUMMY_AK}\naws_secret_access_key = {DUMMY_SK}\n"
    );
    assert!(fs::write(&creds_file, ini_body).is_ok());
    std::env::set_var("USERPROFILE", &root);

    let resolved = resolve_aws_credentials(Some("p2a-readonly"));
    assert!(resolved.is_ok(), "expected USERPROFILE credentials to load");
    if let Ok(c) = resolved {
        assert_eq!(c.access_key_id, DUMMY_AK);
        assert_eq!(c.secret_access_key.expose_secret(), DUMMY_SK);
    }

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn resolve_credentials_trims_aws_session_token_from_env() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _guard = EnvGuard::clear_aws_env();

    std::env::set_var("AWS_ACCESS_KEY_ID", "  ASIAIOSFODNN7EXAMPLE ");
    std::env::set_var("AWS_SECRET_ACCESS_KEY", format!(" {DUMMY_SK}\n"));
    std::env::set_var("AWS_SESSION_TOKEN", format!("  {DUMMY_ST}\r\n"));

    let resolved = resolve_aws_credentials(None);
    assert!(resolved.is_ok());
    if let Ok(c) = resolved {
        assert_eq!(c.access_key_id, "ASIAIOSFODNN7EXAMPLE");
        assert_eq!(c.secret_access_key.expose_secret(), DUMMY_SK);
        assert_eq!(
            c.session_token.as_ref().map(|s| s.expose_secret()),
            Some(DUMMY_ST)
        );
    }
}

#[test]
fn sign_aws_request_includes_session_token_in_canonical_and_signed_headers() {
    let req = SigV4Request {
        service: "ec2",
        region: "us-east-1",
        method: "GET",
        host: "ec2.us-east-1.amazonaws.com",
        canonical_uri: "/",
        canonical_query: "Action=DescribeVpcs&Version=2016-11-15",
        payload: b"",
    };
    let amz_date = "20261213T051011Z";
    let date_stamp = "20261213";

    let static_creds = AwsCredentials {
        access_key_id: DUMMY_AK.to_string(),
        secret_access_key: SecretString::new(DUMMY_SK),
        session_token: None,
    };
    let static_headers =
        sign_aws_request_with_timestamps(&static_creds, &req, amz_date, date_stamp);
    let static_auth = static_headers
        .iter()
        .find(|(k, _)| k == "Authorization")
        .map(|(_, v)| v.as_str())
        .unwrap_or_default();
    assert!(static_auth.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date,"));
    assert!(!static_headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("x-amz-security-token")));

    let temp_creds = AwsCredentials {
        access_key_id: "ASIAIOSFODNN7EXAMPLE".to_string(),
        secret_access_key: SecretString::new(DUMMY_SK),
        session_token: Some(SecretString::new(format!("  {DUMMY_ST}  "))),
    };
    let temp_headers = sign_aws_request_with_timestamps(&temp_creds, &req, amz_date, date_stamp);
    let st_hdr = temp_headers
        .iter()
        .find(|(k, _)| k == "x-amz-security-token")
        .map(|(_, v)| v.as_str());
    assert_eq!(st_hdr, Some(DUMMY_ST));

    let temp_auth = temp_headers
        .iter()
        .find(|(k, _)| k == "Authorization")
        .map(|(_, v)| v.as_str())
        .unwrap_or_default();
    assert!(temp_auth.contains(
        "Credential=ASIAIOSFODNN7EXAMPLE/20261213/us-east-1/ec2/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-security-token, Signature="
    ));

    let payload_hash = hex::encode(Sha256::digest(b""));
    let expected_canonical = format!(
        "GET\n/\nAction=DescribeVpcs&Version=2016-11-15\nhost:ec2.us-east-1.amazonaws.com\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\nx-amz-security-token:{DUMMY_ST}\n\nhost;x-amz-content-sha256;x-amz-date;x-amz-security-token\n{payload_hash}"
    );
    let expected_sts = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n20261213/us-east-1/ec2/aws4_request\n{}",
        hex::encode(Sha256::digest(expected_canonical.as_bytes()))
    );
    let k_date = hmac_sha256(format!("AWS4{DUMMY_SK}").as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, b"us-east-1");
    let k_service = hmac_sha256(&k_region, b"ec2");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let expected_sig = hex::encode(hmac_sha256(&k_signing, expected_sts.as_bytes()));
    assert!(temp_auth.ends_with(&format!("Signature={expected_sig}")));
}
