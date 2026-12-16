//! Shared `ModelProfileRepository` validation, normalization, volatile BYOK state, and
//! secret-atomicity contract helpers (`ADR-023`).

use std::sync::{Arc, RwLock};

use p2a_ports::{
    port_error_codes, ModelProfileRepository, ModelStorageMode, PortError, PortErrorCategory,
    ReasoningEffort, SecretKey, SecretReader, SecretStore, SecretString, SecretWriter,
    SessionModelProfile,
};
use p2a_security::InMemorySecretStore;

/// Validates that a custom model profile ID is 1..=128 safe ASCII characters without `..`.
pub fn validate_profile_id(id: &str) -> Result<(), PortError> {
    if id.is_empty()
        || id.len() > 128
        || id.contains("..")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Err(PortError::invalid_input(
            "profile id must be 1..=128 ASCII alphanumeric, '_', '-', or '.' characters without '..'",
        ));
    }
    Ok(())
}

/// Normalizes a profile returned from storage (`Auto -> None`, actual `has_api_key`, `storage_mode`).
pub fn normalize_profile_read(
    mut profile: SessionModelProfile,
    has_api_key: bool,
    storage_mode: ModelStorageMode,
) -> SessionModelProfile {
    profile.has_api_key = has_api_key;
    profile.storage_mode = storage_mode;
    profile.reasoning_effort = profile
        .reasoning_effort
        .filter(|e| *e != ReasoningEffort::Auto);
    profile
}

/// Verifies that `store` and `profile` both uphold `expected_mode`.
pub fn assert_storage_mode(
    store: &dyn ModelProfileRepository,
    profile: &SessionModelProfile,
    expected_mode: ModelStorageMode,
) -> Result<(), PortError> {
    if store.persistent_storage_mode() != expected_mode {
        return Err(PortError::new(
            port_error_codes::INTERNAL,
            PortErrorCategory::Internal,
            format!(
                "model profile repository storage_mode mismatch: expected {}, found {}",
                expected_mode.as_str(),
                store.persistent_storage_mode().as_str()
            ),
            false,
        ));
    }
    if profile.storage_mode != expected_mode {
        return Err(PortError::new(
            port_error_codes::INTERNAL,
            PortErrorCategory::Internal,
            format!(
                "model profile '{}' storage_mode mismatch: expected {}, found {}",
                profile.id,
                expected_mode.as_str(),
                profile.storage_mode.as_str()
            ),
            false,
        ));
    }
    Ok(())
}

/// Maps a supported AI protocol string to its canonical BYOK [`SecretKey`].
pub fn protocol_secret_key(protocol: &str) -> Option<SecretKey> {
    match protocol.trim().to_ascii_lowercase().as_str() {
        "openai" | "gemini" | "bedrock" | "openai_compatible" | "anthropic_compatible" => {
            Some(SecretKey::provider_api_key(protocol))
        }
        _ => None,
    }
}

pub(crate) fn delete_profile_secret_allowing_not_found(
    secrets: &dyn SecretStore,
    profile_id: &str,
) -> Result<(), PortError> {
    let secret_key = SecretKey::session_model_profile_api_key(profile_id);
    match secrets.delete_secret(&secret_key) {
        Err(err) if err.category == PortErrorCategory::NotFound => Ok(()),
        other => other,
    }
}

pub(crate) fn apply_profile_secret_mutation(
    secrets: &dyn SecretStore,
    profile_id: &str,
    api_key: Option<&SecretString>,
    clear_api_key: bool,
) -> Result<bool, PortError> {
    let secret_key = SecretKey::session_model_profile_api_key(profile_id);
    if clear_api_key {
        delete_profile_secret_allowing_not_found(secrets, profile_id)?;
        if secrets.get_secret(&secret_key)?.is_some() {
            return Err(PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed clearing API key for profile '{profile_id}' from secret store"),
                false,
            ));
        }
        return Ok(false);
    }
    if let Some(secret) = api_key {
        secrets.set_secret(&secret_key, secret)?;
        return Ok(true);
    }
    Ok(secrets.get_secret(&secret_key).ok().flatten().is_some())
}

/// Shared RAM-only session BYOK secret + `openai_compatible` base URL state (`ADR-023`).
pub(crate) struct VolatileSessionByokState {
    pub(crate) secrets: Arc<InMemorySecretStore>,
    openai_compatible_base_url: RwLock<Option<String>>,
}

impl std::fmt::Debug for VolatileSessionByokState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VolatileSessionByokState").finish()
    }
}

impl VolatileSessionByokState {
    pub(crate) fn new(secrets: Arc<InMemorySecretStore>) -> Self {
        Self {
            secrets,
            openai_compatible_base_url: RwLock::new(None),
        }
    }

    pub(crate) fn get_provider_secret(
        &self,
        provider: &str,
    ) -> Result<Option<SecretString>, PortError> {
        let Some(key) = protocol_secret_key(provider) else {
            return Ok(None);
        };
        self.secrets.get_secret(&key)
    }

    pub(crate) fn set_provider_secret(
        &self,
        provider: &str,
        api_key: Option<&SecretString>,
    ) -> Result<(), PortError> {
        let Some(key) = protocol_secret_key(provider) else {
            return Err(PortError::not_supported(format!(
                "unsupported BYOK provider '{provider}'"
            )));
        };
        match api_key {
            Some(secret) => self.secrets.set_secret(&key, secret),
            None => self.secrets.delete_secret(&key),
        }
    }

    pub(crate) fn get_openai_compatible_base_url(&self) -> Result<Option<String>, PortError> {
        let guard = self
            .openai_compatible_base_url
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(guard.clone())
    }

    pub(crate) fn set_openai_compatible_base_url(
        &self,
        base_url: Option<&str>,
    ) -> Result<(), PortError> {
        let mut guard = self
            .openai_compatible_base_url
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = base_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Ok(())
    }
}
