//! Persistent SQLite + SecretStore `ModelProfileRepository` & `SessionByokStore` implementation (`WL-2`).
//!
//! Stores ONLY non-secret profile metadata in SQLite (`ModelProfileMetadataRepository`)
//! and per-profile API keys exclusively in `SecretStore` (OS Keyring or RAM).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_ports::{
    ModelProfileMetadataRecord, ModelProfileMetadataRepository, ModelProfileRepository,
    ModelStorageMode, PortError, ReasoningEffort, SecretKey, SecretReader, SecretStore,
    SecretString, SessionByokStore, SessionModelProfile,
};
use p2a_security::InMemorySecretStore;

use super::contract::{
    apply_profile_secret_mutation, delete_profile_secret_allowing_not_found,
    normalize_profile_read, validate_profile_id, VolatileSessionByokState,
};

/// Persistent `ModelProfileRepository` & `SessionByokStore` composing SQLite metadata with OS Keyring / RAM `SecretStore`,
/// while isolating volatile session BYOK provider keys strictly in RAM (`InMemorySecretStore`).
pub struct PersistentModelProfileStore {
    repo: Arc<dyn ModelProfileMetadataRepository>,
    secrets: Arc<dyn SecretStore>,
    volatile_secrets: Arc<InMemorySecretStore>,
    volatile_byok: VolatileSessionByokState,
    storage_mode: ModelStorageMode,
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
        let volatile_secrets = Arc::new(InMemorySecretStore::new());
        Self {
            repo,
            secrets,
            volatile_secrets: Arc::clone(&volatile_secrets),
            volatile_byok: VolatileSessionByokState::new(volatile_secrets),
            storage_mode,
        }
    }

    pub fn with_volatile_session_secrets(
        mut self,
        volatile_session_secrets: Arc<InMemorySecretStore>,
    ) -> Self {
        self.volatile_secrets = Arc::clone(&volatile_session_secrets);
        self.volatile_byok = VolatileSessionByokState::new(volatile_session_secrets);
        self
    }

    pub fn volatile_session_secrets(&self) -> Arc<InMemorySecretStore> {
        Arc::clone(&self.volatile_secrets)
    }

    pub fn storage_mode(&self) -> ModelStorageMode {
        self.storage_mode
    }
}

impl ModelProfileRepository for PersistentModelProfileStore {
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

        let has_api_key = match apply_profile_secret_mutation(
            self.secrets.as_ref(),
            &profile.id,
            api_key,
            clear_api_key,
        ) {
            Ok(has_key) => has_key,
            Err(err) => {
                if let Some(prev) = prior {
                    let _ = self.repo.upsert_metadata(&prev);
                } else {
                    let _ = self.repo.delete_metadata(&profile.id);
                }
                return Err(err);
            }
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
        if let Err(err) =
            delete_profile_secret_allowing_not_found(self.secrets.as_ref(), profile_id)
        {
            let _ = self.repo.upsert_metadata(&prior);
            return Err(err);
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
}

impl SessionByokStore for PersistentModelProfileStore {
    fn get_session_provider_secret(
        &self,
        provider: &str,
    ) -> Result<Option<SecretString>, PortError> {
        self.volatile_byok.get_provider_secret(provider)
    }

    fn set_session_provider_secret(
        &self,
        provider: &str,
        api_key: Option<&SecretString>,
    ) -> Result<(), PortError> {
        self.volatile_byok.set_provider_secret(provider, api_key)
    }

    fn delete_session_provider_secret(&self, provider: &str) -> Result<(), PortError> {
        self.volatile_byok.set_provider_secret(provider, None)
    }

    fn get_openai_compatible_base_url(&self) -> Result<Option<String>, PortError> {
        self.volatile_byok.get_openai_compatible_base_url()
    }

    fn set_openai_compatible_base_url(&self, base_url: Option<&str>) -> Result<(), PortError> {
        self.volatile_byok.set_openai_compatible_base_url(base_url)
    }
}

fn row_to_profile(
    row: ModelProfileMetadataRecord,
    has_api_key: bool,
    storage_mode: ModelStorageMode,
) -> SessionModelProfile {
    normalize_profile_read(
        SessionModelProfile {
            id: row.id,
            provider_preset: row.provider_preset,
            protocol: row.protocol,
            model_id: row.model_id,
            base_url: row.base_url,
            has_api_key,
            storage_mode,
            reasoning_effort: row.reasoning_effort,
            max_output_tokens: row.max_output_tokens,
        },
        has_api_key,
        storage_mode,
    )
}

fn unix_now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}
