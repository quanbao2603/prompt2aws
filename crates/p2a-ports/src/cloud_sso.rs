//! Pure AWS IAM Identity Center (SSO) OIDC Device Authorization contracts and validators.
//!
//! Zero OS/network/secret storage dependencies; actual OIDC/Portal HTTP transport and RAM-only
//! session credential storage live strictly in outer `p2a-adapters`.

use serde::{Deserialize, Serialize};

use crate::ai::BoxFuture;
use crate::cloud::EphemeralAwsCredentials;
use crate::error::PortError;
use crate::runtime_workspace::CancellationCheck;

/// Validates an AWS IAM Identity Center SSO Start URL (strict `https://` without userinfo/whitespace).
pub fn validate_aws_sso_start_url(raw: &str) -> Result<String, PortError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 512
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f || b == b' ')
        || trimmed.contains('@')
    {
        return Err(PortError::invalid_input(
            "invalid SSO start URL; expected https://<host>/start without spaces or userinfo",
        ));
    }
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return Err(PortError::invalid_input(
            "SSO start URL must start with https://",
        ));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || !authority.contains('.') || authority == "." {
        return Err(PortError::invalid_input(
            "SSO start URL must include a valid hostname",
        ));
    }
    Ok(trimmed.to_string())
}

/// Validates an AWS region slug (`^[a-z]{2}(-[a-z]+)+-[0-9]+$`, `<= 32` chars) for safe hostnames.
pub fn validate_aws_region_slug(raw: &str) -> Result<String, PortError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return Err(PortError::invalid_input(
            "invalid AWS region; expected e.g. 'us-east-1'",
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('-').collect();
    if parts.len() < 3
        || parts[0].len() != 2
        || !parts[0].bytes().all(|b| b.is_ascii_lowercase())
        || !parts
            .last()
            .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        || !parts[1..parts.len() - 1]
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_lowercase()))
    {
        return Err(PortError::invalid_input(
            "invalid AWS region; expected e.g. 'us-east-1'",
        ));
    }
    Ok(lower)
}

/// Validates a 12-digit numeric AWS account ID.
pub fn validate_aws_account_id(raw: &str) -> Result<String, PortError> {
    let trimmed = raw.trim();
    if trimmed.len() == 12 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        Ok(trimmed.to_string())
    } else {
        Err(PortError::invalid_input(
            "invalid AWS account ID; expected exactly 12 digits",
        ))
    }
}

/// Masks an AWS access key ID for UI display (e.g. `ASIA••••WXYZ`).
pub fn mask_access_key_id(ak: &str) -> String {
    let trimmed = ak.trim();
    if trimmed.len() < 8 {
        return "••••".to_string();
    }
    let prefix = &trimmed[..4.min(trimmed.len())];
    let suffix = &trimmed[trimmed.len().saturating_sub(4)..];
    format!("{prefix}••••{suffix}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwsSsoStartRequest {
    pub start_url: String,
    pub sso_region: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwsSsoDeviceAuth {
    pub device_session_id: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in_secs: u64,
    pub interval_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwsSsoAccount {
    pub account_id: String,
    pub account_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_address: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwsSsoRole {
    pub account_id: String,
    pub role_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AwsSsoPollOutcome {
    Pending { interval_secs: u64 },
    Authorized { accounts: Vec<AwsSsoAccount> },
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwsSsoCredentialsGrant {
    pub aws_session_id: String,
    pub account_id: String,
    pub role_name: String,
    pub access_key_id_masked: String,
    pub expires_at_epoch_secs: u64,
}

/// Outbound port for AWS IAM Identity Center (SSO) OIDC Device Authorization + RAM credential cache.
pub trait AwsSsoAuthPort: Send + Sync {
    fn is_available(&self) -> bool;

    fn start_device_auth<'a>(
        &'a self,
        req: AwsSsoStartRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AwsSsoDeviceAuth, PortError>>;

    fn poll_device_auth<'a>(
        &'a self,
        device_session_id: &'a str,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AwsSsoPollOutcome, PortError>>;

    fn list_account_roles<'a>(
        &'a self,
        device_session_id: &'a str,
        account_id: &'a str,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Vec<AwsSsoRole>, PortError>>;

    fn assume_role_credentials<'a>(
        &'a self,
        device_session_id: &'a str,
        account_id: &'a str,
        role_name: &'a str,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AwsSsoCredentialsGrant, PortError>>;

    fn resolve_session_credentials(
        &self,
        aws_session_id: &str,
    ) -> Result<EphemeralAwsCredentials, PortError>;

    fn clear_session(&self, session_id: &str);
}
