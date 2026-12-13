//! Pure custom AI model profile store and metadata repository ports (`AGENTS.md` §7.3, `P1-3`, `WL-2`).
//!
//! Stores per-profile API key secrets exclusively in `SecretStore` (OS Keyring or RAM),
//! NEVER in SQLite, disk, or browser storage.

use serde::{Deserialize, Serialize};

use crate::ai::ReasoningEffort;
use crate::error::PortError;
use crate::secret::SecretString;

/// Where a custom AI model profile's API key secret is stored at runtime (`WL-2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelStorageMode {
    Keyring,
    #[default]
    Memory,
}

impl ModelStorageMode {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Keyring => "keyring",
            Self::Memory => "memory",
        }
    }
}

/// Custom AI model profile metadata (never contains or serializes raw secrets).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionModelProfile {
    pub id: String,
    pub provider_preset: String,
    pub protocol: String,
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub has_api_key: bool,
    #[serde(default)]
    pub storage_mode: ModelStorageMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
}

/// Non-secret persisted SQLite row for a custom AI model profile (`WL-2`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelProfileMetadataRecord {
    pub id: String,
    pub provider_preset: String,
    pub protocol: String,
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    pub sort_order: i64,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

/// Pure repository port for persisting non-secret custom AI model profile metadata (`WL-2`).
pub trait ModelProfileMetadataRepository: Send + Sync {
    fn list_metadata(&self) -> Result<Vec<ModelProfileMetadataRecord>, PortError>;
    fn get_metadata(&self, id: &str) -> Result<Option<ModelProfileMetadataRecord>, PortError>;
    fn upsert_metadata(&self, record: &ModelProfileMetadataRecord) -> Result<(), PortError>;
    fn delete_metadata(&self, id: &str) -> Result<bool, PortError>;
}

/// Single-purpose port managing custom AI model profiles and their scoped per-profile API key secrets.
pub trait ModelProfileStore: Send + Sync {
    /// Lists all custom model profiles without exposing secret material.
    fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, PortError>;

    /// Upserts a validated custom model profile.
    ///
    /// When `api_key` is `Some`, updates/sets the profile's scoped secret; when `None`,
    /// preserves any existing secret already attached to `profile.id`.
    fn save_profile(
        &self,
        profile: SessionModelProfile,
        api_key: Option<&SecretString>,
    ) -> Result<SessionModelProfile, PortError> {
        self.save_profile_with_clear(profile, api_key, false)
    }

    /// Upserts a validated custom model profile, clearing any stored API key when `clear_api_key` is `true`.
    fn save_profile_with_clear(
        &self,
        profile: SessionModelProfile,
        api_key: Option<&SecretString>,
        clear_api_key: bool,
    ) -> Result<SessionModelProfile, PortError>;

    /// Reports where persistent custom model profile secrets are stored (`"keyring"` vs `"memory"`).
    fn persistent_storage_mode(&self) -> ModelStorageMode {
        ModelStorageMode::Memory
    }

    /// Deletes a custom model profile and wipes its associated secret.
    /// Returns `PortErrorCategory::NotFound` if `profile_id` does not exist.
    fn delete_profile(&self, profile_id: &str) -> Result<(), PortError>;

    /// Retrieves a profile together with its scoped secret (if configured).
    fn get_profile_with_secret(
        &self,
        profile_id: &str,
    ) -> Result<Option<(SessionModelProfile, Option<SecretString>)>, PortError>;

    /// Legacy BYOK compatibility helper: reads a volatile session key for `provider`.
    fn get_session_provider_secret(
        &self,
        _provider: &str,
    ) -> Result<Option<SecretString>, PortError> {
        Ok(None)
    }

    /// Legacy BYOK compatibility helper: sets or clears a volatile RAM-only session key for `provider`.
    fn set_session_provider_secret(
        &self,
        _provider: &str,
        _api_key: Option<&SecretString>,
    ) -> Result<(), PortError> {
        Err(PortError::not_supported(
            "legacy session provider secrets are not supported by this ModelProfileStore",
        ))
    }

    /// Legacy BYOK compatibility helper: deletes a volatile RAM-only session key for `provider`.
    fn delete_session_provider_secret(&self, provider: &str) -> Result<(), PortError> {
        self.set_session_provider_secret(provider, None)
    }

    /// Legacy BYOK compatibility helper: reads the volatile `openai_compatible` base URL.
    fn get_openai_compatible_base_url(&self) -> Result<Option<String>, PortError> {
        Ok(None)
    }

    /// Legacy BYOK compatibility helper: sets or clears the volatile `openai_compatible` base URL.
    fn set_openai_compatible_base_url(&self, _base_url: Option<&str>) -> Result<(), PortError> {
        Err(PortError::not_supported(
            "legacy openai_compatible base URL is not supported by this ModelProfileStore",
        ))
    }
}
