//! Persistent SQLite + SecretStore `ModelProfileStore` implementation (`WL-2`).
//!
//! Stores ONLY non-secret profile metadata in SQLite (`ModelProfileMetadataRepository`)
//! and per-profile API keys exclusively in `SecretStore` (OS Keyring or RAM).

use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_ports::{
    ModelProfileMetadataRecord, ModelProfileMetadataRepository, ModelProfileStore,
    ModelStorageMode, PortError, PortErrorCategory, ReasoningEffort, SecretKey, SecretStore,
    SecretString, SessionModelProfile,
};
use p2a_security::InMemorySecretStore;

use crate::ai_adapters::protocol_secret_key;

/// Persistent `ModelProfileStore` composing SQLite metadata with OS Keyring / RAM `SecretStore`,
/// while isolating volatile session BYOK provider keys strictly in RAM (`InMemorySecretStore`).
pub struct PersistentModelProfileStore {
    repo: Arc<dyn ModelProfileMetadataRepository>,
    secrets: Arc<dyn SecretStore>,
    volatile_session_secrets: Arc<InMemorySecretStore>,
    storage_mode: ModelStorageMode,
    openai_compatible_base_url: RwLock<Option<String>>,
}

impl std::fmt::Debug for PersistentModelProfileStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersistentModelProfileStore")
            .field("storage_mode", &self.storage_mode)
            .finish()
    }
}

impl PersistentModelProfileStore {
    pub fn new(
        repo: Arc<dyn ModelProfileMetadataRepository>,
        secrets: Arc<dyn SecretStore>,
        storage_mode: ModelStorageMode,
    ) -> Self {
        Self {
            repo,
            secrets,
            volatile_session_secrets: Arc::new(InMemorySecretStore::new()),
            storage_mode,
            openai_compatible_base_url: RwLock::new(None),
        }
    }

    pub fn with_volatile_session_secrets(
        mut self,
        volatile_session_secrets: Arc<InMemorySecretStore>,
    ) -> Self {
        self.volatile_session_secrets = volatile_session_secrets;
        self
    }

    pub fn volatile_session_secrets(&self) -> Arc<InMemorySecretStore> {
        Arc::clone(&self.volatile_session_secrets)
    }

    pub fn storage_mode(&self) -> ModelStorageMode {
        self.storage_mode
    }
}

impl ModelProfileStore for PersistentModelProfileStore {
    fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, PortError> {
        let rows = self.repo.list_metadata()?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let has_key = validate_profile_id(&row.id).is_ok()
                    && self
                        .secrets
                        .get_secret(&SecretKey::session_model_profile_api_key(&row.id))
                        .ok()
                        .flatten()
                        .is_some();
                row_to_profile(row, has_key, self.storage_mode)
            })
            .collect())
    }

    fn save_profile(
        &self,
        profile: SessionModelProfile,
        api_key: Option<&SecretString>,
    ) -> Result<SessionModelProfile, PortError> {
        self.save_profile_with_clear(profile, api_key, false)
    }

    fn save_profile_with_clear(
        &self,
        profile: SessionModelProfile,
        api_key: Option<&SecretString>,
        clear_api_key: bool,
    ) -> Result<SessionModelProfile, PortError> {
        validate_profile_id(&profile.id)?;
        let prior = self.repo.get_metadata(&profile.id)?;
        let now_ms = unix_now_millis();
        let record = ModelProfileMetadataRecord {
            id: profile.id.clone(),
            provider_preset: profile.provider_preset.clone(),
            protocol: profile.protocol.clone(),
            model_id: profile.model_id.clone(),
            base_url: profile.base_url.clone(),
            reasoning_effort: profile
                .reasoning_effort
                .filter(|e| *e != ReasoningEffort::Auto),
            max_output_tokens: profile.max_output_tokens,
            sort_order: prior.as_ref().map_or(0, |r| r.sort_order),
            created_at_ms: prior.as_ref().map_or(now_ms, |r| r.created_at_ms),
            updated_at_ms: now_ms,
        };
        self.repo.upsert_metadata(&record)?;

        let secret_key = SecretKey::session_model_profile_api_key(&profile.id);
        let secret_res = if clear_api_key {
            match self.secrets.delete_secret(&secret_key) {
                Err(err) if err.category == PortErrorCategory::NotFound => Ok(()),
                other => other,
            }
            .and_then(|()| {
                if self.secrets.get_secret(&secret_key)?.is_some() {
                    Err(PortError::new(
                        p2a_ports::port_error_codes::INTERNAL,
                        PortErrorCategory::Internal,
                        format!(
                            "failed clearing API key for profile '{}' from persistent secret store",
                            profile.id
                        ),
                        false,
                    ))
                } else {
                    Ok(())
                }
            })
        } else if let Some(secret) = api_key {
            self.secrets.set_secret(&secret_key, secret)
        } else {
            Ok(())
        };

        if let Err(err) = secret_res {
            if let Some(prev) = prior {
                let _ = self.repo.upsert_metadata(&prev);
            } else {
                let _ = self.repo.delete_metadata(&profile.id);
            }
            return Err(err);
        }

        let has_api_key = if clear_api_key {
            false
        } else if api_key.is_some() {
            true
        } else {
            self.secrets
                .get_secret(&secret_key)
                .ok()
                .flatten()
                .is_some()
        };
        Ok(row_to_profile(record, has_api_key, self.storage_mode))
    }

    fn delete_profile(&self, profile_id: &str) -> Result<(), PortError> {
        validate_profile_id(profile_id)?;
        let Some(prior) = self.repo.get_metadata(profile_id)? else {
            return Err(PortError::not_found(format!(
                "session model profile '{profile_id}' not found"
            )));
        };
        if !self.repo.delete_metadata(profile_id)? {
            return Err(PortError::not_found(format!(
                "session model profile '{profile_id}' not found"
            )));
        }
        if let Err(err) = self
            .secrets
            .delete_secret(&SecretKey::session_model_profile_api_key(profile_id))
        {
            if err.category != PortErrorCategory::NotFound {
                let _ = self.repo.upsert_metadata(&prior);
                return Err(err);
            }
        }
        Ok(())
    }

    fn get_profile_with_secret(
        &self,
        profile_id: &str,
    ) -> Result<Option<(SessionModelProfile, Option<SecretString>)>, PortError> {
        if validate_profile_id(profile_id).is_err() {
            return Ok(None);
        }
        let Some(row) = self.repo.get_metadata(profile_id)? else {
            return Ok(None);
        };
        let secret = self
            .secrets
            .get_secret(&SecretKey::session_model_profile_api_key(&row.id))?;
        let has_key = secret.is_some();
        Ok(Some((
            row_to_profile(row, has_key, self.storage_mode),
            secret,
        )))
    }

    fn persistent_storage_mode(&self) -> ModelStorageMode {
        self.storage_mode
    }

    fn get_session_provider_secret(
        &self,
        provider: &str,
    ) -> Result<Option<SecretString>, PortError> {
        let Some(key) = protocol_secret_key(provider) else {
            return Ok(None);
        };
        self.volatile_session_secrets.get_secret(&key)
    }

    fn set_session_provider_secret(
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
            Some(secret) => self.volatile_session_secrets.set_secret(&key, secret),
            None => self.volatile_session_secrets.delete_secret(&key),
        }
    }

    fn delete_session_provider_secret(&self, provider: &str) -> Result<(), PortError> {
        self.set_session_provider_secret(provider, None)
    }

    fn get_openai_compatible_base_url(&self) -> Result<Option<String>, PortError> {
        let guard = self
            .openai_compatible_base_url
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(guard.clone())
    }

    fn set_openai_compatible_base_url(&self, base_url: Option<&str>) -> Result<(), PortError> {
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

fn validate_profile_id(id: &str) -> Result<(), PortError> {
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

fn row_to_profile(
    row: ModelProfileMetadataRecord,
    has_api_key: bool,
    storage_mode: ModelStorageMode,
) -> SessionModelProfile {
    SessionModelProfile {
        id: row.id,
        provider_preset: row.provider_preset,
        protocol: row.protocol,
        model_id: row.model_id,
        base_url: row.base_url,
        has_api_key,
        storage_mode,
        reasoning_effort: row.reasoning_effort.filter(|e| *e != ReasoningEffort::Auto),
        max_output_tokens: row.max_output_tokens,
    }
}

fn unix_now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}
