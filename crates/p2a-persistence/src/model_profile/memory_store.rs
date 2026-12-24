//! RAM-only `ModelProfileRepository` and `SessionByokStore` implementation (`P0-6`, `ADR-023`).

use std::sync::{Arc, RwLock};

use p2a_ports::{
    ModelProfileRepository, ModelStorageMode, PortError, SecretKey, SecretReader, SecretStore,
    SecretString, SessionByokStore, SessionModelProfile,
};
use p2a_security::InMemorySecretStore;

use super::contract::{
    apply_profile_secret_mutation, delete_profile_secret_allowing_not_found,
    normalize_profile_read, validate_profile_id, VolatileSessionByokState,
};

/// RAM-only `ModelProfileRepository` + `SessionByokStore` backed by `InMemorySecretStore`.
pub struct InMemoryModelProfileStore {
    profiles: RwLock<Vec<SessionModelProfile>>,
    secrets: Arc<dyn SecretStore>,
    volatile_byok: VolatileSessionByokState,
}

impl std::fmt::Debug for InMemoryModelProfileStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InMemoryModelProfileStore")
            .field("storage_mode", &ModelStorageMode::Memory)
            .finish()
    }
}

impl Default for InMemoryModelProfileStore {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryModelProfileStore {
    pub fn new() -> Self {
        Self::with_secrets(Arc::new(InMemorySecretStore::new()))
    }

    pub fn with_secrets(secrets: Arc<dyn SecretStore>) -> Self {
        Self {
            profiles: RwLock::new(Vec::new()),
            secrets,
            volatile_byok: VolatileSessionByokState::new(Arc::new(InMemorySecretStore::new())),
        }
    }

    pub fn storage_mode(&self) -> ModelStorageMode {
        ModelStorageMode::Memory
    }
}

impl ModelProfileRepository for InMemoryModelProfileStore {
    fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, PortError> {
        let guard = self
            .profiles
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(guard
            .iter()
            .cloned()
            .map(|p| {
                let has_key = validate_profile_id(&p.id).is_ok()
                    && self
                        .secrets
                        .get_secret(&SecretKey::session_model_profile_api_key(&p.id))
                        .ok()
                        .flatten()
                        .is_some();
                normalize_profile_read(p, has_key, ModelStorageMode::Memory)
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
        let mut guard = self
            .profiles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let prior_idx = guard.iter().position(|p| p.id == profile.id);
        let prior = prior_idx.map(|idx| guard[idx].clone());
        let staged = normalize_profile_read(profile.clone(), false, ModelStorageMode::Memory);
        match prior_idx {
            Some(idx) => guard[idx] = staged.clone(),
            None => guard.push(staged.clone()),
        }

        let has_api_key = match apply_profile_secret_mutation(
            self.secrets.as_ref(),
            &profile.id,
            api_key,
            clear_api_key,
        ) {
            Ok(has_key) => has_key,
            Err(err) => {
                match (prior_idx, prior) {
                    (Some(idx), Some(prev)) => guard[idx] = prev,
                    (None, None) => {
                        if let Some(pos) = guard.iter().position(|p| p.id == profile.id) {
                            guard.remove(pos);
                        }
                    }
                    _ => {}
                }
                return Err(err);
            }
        };

        let saved = normalize_profile_read(staged, has_api_key, ModelStorageMode::Memory);
        if let Some(existing) = guard.iter_mut().find(|p| p.id == saved.id) {
            *existing = saved.clone();
        }
        Ok(saved)
    }

    fn delete_profile(&self, profile_id: &str) -> Result<(), PortError> {
        validate_profile_id(profile_id)?;
        let mut guard = self
            .profiles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(pos) = guard.iter().position(|p| p.id == profile_id) else {
            return Err(PortError::not_found(format!(
                "session model profile '{profile_id}' not found"
            )));
        };
        let prior = guard.remove(pos);
        if let Err(err) =
            delete_profile_secret_allowing_not_found(self.secrets.as_ref(), profile_id)
        {
            guard.insert(pos, prior);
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
        let guard = self
            .profiles
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(found) = guard.iter().find(|p| p.id == profile_id).cloned() else {
            return Ok(None);
        };
        let secret = self
            .secrets
            .get_secret(&SecretKey::session_model_profile_api_key(&found.id))?;
        let has_key = secret.is_some();
        Ok(Some((
            normalize_profile_read(found, has_key, ModelStorageMode::Memory),
            secret,
        )))
    }

    fn persistent_storage_mode(&self) -> ModelStorageMode {
        ModelStorageMode::Memory
    }
}

impl SessionByokStore for InMemoryModelProfileStore {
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
