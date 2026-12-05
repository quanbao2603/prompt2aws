//! Pure RAM-only session model profile store port (`AGENTS.md` §7.3, `P1-3`).
//!
//! Stores custom AI model profiles and their scoped per-profile API keys exclusively in RAM
//! (never serialized to SQLite, disk, or browser storage).

use serde::{Deserialize, Serialize};

use crate::error::PortError;
use crate::secret::SecretString;

/// RAM-only session custom AI model profile metadata (never contains or serializes raw secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionModelProfile {
    pub id: String,
    pub provider_preset: String,
    pub protocol: String,
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub has_api_key: bool,
}

/// Single-purpose port managing ephemeral RAM-only custom AI model profiles and their
/// scoped per-profile API key secrets (`P1-3`).
pub trait ModelProfileStore: Send + Sync {
    /// Lists all RAM-only custom model profiles without exposing secret material.
    fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, PortError>;

    /// Upserts a validated custom model profile.
    ///
    /// When `api_key` is `Some`, updates/sets the profile's scoped RAM secret; when `None`,
    /// preserves any existing secret already attached to `profile.id`.
    fn save_profile(
        &self,
        profile: SessionModelProfile,
        api_key: Option<&SecretString>,
    ) -> Result<SessionModelProfile, PortError>;

    /// Deletes a custom model profile and wipes its associated RAM secret.
    /// Returns `PortErrorCategory::NotFound` if `profile_id` does not exist.
    fn delete_profile(&self, profile_id: &str) -> Result<(), PortError>;

    /// Retrieves a profile together with its scoped RAM secret (if configured).
    fn get_profile_with_secret(
        &self,
        profile_id: &str,
    ) -> Result<Option<(SessionModelProfile, Option<SecretString>)>, PortError>;

    /// Legacy BYOK compatibility helper: reads a volatile RAM session key for `provider`.
    fn get_session_provider_secret(
        &self,
        _provider: &str,
    ) -> Result<Option<SecretString>, PortError> {
        Ok(None)
    }

    /// Legacy BYOK compatibility helper: sets or clears a volatile RAM session key for `provider`.
    fn set_session_provider_secret(
        &self,
        _provider: &str,
        _api_key: Option<&SecretString>,
    ) -> Result<(), PortError> {
        Err(PortError::not_supported(
            "legacy session provider secrets are not supported by this ModelProfileStore",
        ))
    }

    /// Legacy BYOK compatibility helper: reads the volatile RAM `openai_compatible` base URL.
    fn get_openai_compatible_base_url(&self) -> Result<Option<String>, PortError> {
        Ok(None)
    }

    /// Legacy BYOK compatibility helper: sets or clears the volatile RAM `openai_compatible` base URL.
    fn set_openai_compatible_base_url(&self, _base_url: Option<&str>) -> Result<(), PortError> {
        Err(PortError::not_supported(
            "legacy openai_compatible base URL is not supported by this ModelProfileStore",
        ))
    }
}
