//! Outbound `CloudDiscoveryFactoryPort` and `AwsProfileDiscoveryPort` implementations (`P0-6`, `P1-3`, `B4-1A`).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use p2a_adapters::cloud::{
    aws_live_capabilities, list_aws_credential_profile_names_from_ini, ministack_capabilities,
};
use p2a_ports::cloud::{AvailableAwsProfiles, AwsProfileDiscoveryPort};
use p2a_ports::{
    CloudDiscoveryFactoryPort, CloudDiscoveryPort, CloudDiscoveryTargetInfo,
    CloudDiscoveryTargetRequest, CloudTargetKind, PortError,
};
use p2a_security::OutboundNetPolicy;

use crate::wiring::build_cloud_discovery_by_target_with_profile;

/// Outbound `CloudDiscoveryFactoryPort` constructing AWS Live, MiniStack, and Mock discovery adapters.
#[derive(Debug, Default, Clone)]
pub struct DefaultCloudDiscoveryFactory {
    policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
}

impl DefaultCloudDiscoveryFactory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_policy_override(policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>) -> Self {
        Self { policy_override }
    }

    fn active_policy_override(&self) -> Option<OutboundNetPolicy> {
        self.policy_override
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl CloudDiscoveryFactoryPort for DefaultCloudDiscoveryFactory {
    fn build_discovery(
        &self,
        req: &CloudDiscoveryTargetRequest,
    ) -> Result<Arc<dyn CloudDiscoveryPort>, PortError> {
        let boxed = build_cloud_discovery_by_target_with_profile(
            &req.target,
            &req.region,
            req.profile.clone(),
            req.ministack_endpoint.as_deref(),
            self.active_policy_override(),
        )?;
        Ok(Arc::from(boxed))
    }

    fn supported_targets(&self) -> Vec<CloudDiscoveryTargetInfo> {
        let aws_live = cfg!(feature = "aws-live");
        vec![
            CloudDiscoveryTargetInfo {
                target: "aws-live".to_string(),
                kind: CloudTargetKind::AwsLive,
                available: aws_live,
                supports_local: false,
                capabilities: aws_live_capabilities(),
                unavailable_reason: (!aws_live).then(|| {
                    "live AWS discovery requires compiling with `--features aws-live`".to_string()
                }),
            },
            local_target("ministack", CloudTargetKind::MiniStack),
            local_target("ministack-live", CloudTargetKind::MiniStack),
            local_target("mock", CloudTargetKind::Mock),
        ]
    }
}

fn local_target(target: &str, kind: CloudTargetKind) -> CloudDiscoveryTargetInfo {
    let capabilities = match kind {
        CloudTargetKind::MiniStack => ministack_capabilities(),
        _ => aws_live_capabilities(),
    };
    CloudDiscoveryTargetInfo {
        target: target.to_string(),
        kind,
        available: true,
        supports_local: true,
        capabilities,
        unavailable_reason: None,
    }
}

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
