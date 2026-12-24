//! OS AWS credentials profile enumeration adapter (`OsAwsProfileDiscovery`).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use p2a_ports::cloud::{AvailableAwsProfiles, AwsProfileDiscoveryPort};

use crate::shared::aws_sigv4::list_aws_credential_profile_names_from_ini;

/// Outbound `AwsProfileDiscoveryPort` enumerating redacted profile names from
/// `AWS_SHARED_CREDENTIALS_FILE` or `~/.aws/credentials` (never exposing secrets or raw paths).
#[derive(Debug, Default, Clone, Copy)]
pub struct OsAwsProfileDiscovery;

impl OsAwsProfileDiscovery {
    pub fn new() -> Self {
        Self
    }

    pub fn list_profiles_at(path: Option<&Path>, has_env_creds: bool) -> AvailableAwsProfiles {
        let Some(cred_path) = path else {
            return map_io_err(ErrorKind::NotFound, has_env_creds, "missing");
        };
        match std::fs::metadata(cred_path) {
            Ok(m) if m.is_dir() => profiles_status(Vec::new(), "unavailable", "is_directory"),
            Ok(_) => match std::fs::read_to_string(cred_path) {
                Ok(raw) => profiles_status(
                    list_aws_credential_profile_names_from_ini(&raw),
                    "shared_credentials_file",
                    "ok",
                ),
                Err(err) => map_io_err(err.kind(), has_env_creds, "invalid_profile"),
            },
            Err(err) => map_io_err(err.kind(), has_env_creds, "missing"),
        }
    }
}

impl AwsProfileDiscoveryPort for OsAwsProfileDiscovery {
    fn list_available_profiles(&self) -> AvailableAwsProfiles {
        let creds_path = std::env::var("AWS_SHARED_CREDENTIALS_FILE")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("USERPROFILE")
                    .or_else(|_| std::env::var("HOME"))
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(|h| PathBuf::from(h).join(".aws").join("credentials"))
            });
        let non_empty = |k: &str| std::env::var(k).ok().is_some_and(|v| !v.trim().is_empty());
        Self::list_profiles_at(
            creds_path.as_deref(),
            non_empty("AWS_ACCESS_KEY_ID") && non_empty("AWS_SECRET_ACCESS_KEY"),
        )
    }
}

fn map_io_err(kind: ErrorKind, has_env_creds: bool, other: &str) -> AvailableAwsProfiles {
    match kind {
        ErrorKind::NotFound if has_env_creds => profiles_status(Vec::new(), "env_only", "ok"),
        ErrorKind::NotFound => profiles_status(Vec::new(), "unavailable", "missing"),
        ErrorKind::PermissionDenied => {
            profiles_status(Vec::new(), "unavailable", "permission_denied")
        }
        _ => profiles_status(Vec::new(), "unavailable", other),
    }
}

fn profiles_status(names: Vec<String>, source: &str, status: &str) -> AvailableAwsProfiles {
    AvailableAwsProfiles {
        names,
        source: source.to_string(),
        redacted_status: status.to_string(),
    }
}
