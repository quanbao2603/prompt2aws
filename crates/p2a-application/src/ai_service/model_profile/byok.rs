//! Volatile RAM session BYOK status, upsert, and delete lifecycle for `ModelProfileService`
//! (`F-R17-07`).

use p2a_ports::{SecretKey, SecretString, BUILTIN_AI_PROVIDERS};

use super::service::ModelProfileService;
use super::types::{
    byok_provider_secret_key, ByokProviderReadiness, ByokProviderSources, ByokStatus,
};
use crate::ApplicationError;

impl ModelProfileService {
    /// Reports boolean configuration status and active storage source per provider without EVER
    /// exposing secret values.
    pub fn byok_status(&self) -> ByokStatus {
        let resolve_provider = |provider: &str, key: SecretKey| -> (bool, String) {
            if self
                .session_byok
                .get_session_provider_secret(provider)
                .ok()
                .flatten()
                .is_some()
            {
                return (true, "memory".to_string());
            }
            if let Some(ref persistent) = self.persistent_only_secrets {
                if persistent.get_secret(&key).ok().flatten().is_some() {
                    return (
                        true,
                        self.profiles.persistent_storage_mode().as_str().to_string(),
                    );
                }
            }
            if let Some(ref env_store) = self.env_secrets {
                if env_store.get_secret(&key).ok().flatten().is_some() {
                    return (true, "env".to_string());
                }
            }
            if self.persistent_only_secrets.is_none()
                && self.env_secrets.is_none()
                && self
                    .default_secrets
                    .get_secret(&key)
                    .ok()
                    .flatten()
                    .is_some()
            {
                return (
                    true,
                    self.profiles.persistent_storage_mode().as_str().to_string(),
                );
            }
            (false, "none".to_string())
        };

        let mut providers = ByokProviderReadiness::default();
        let mut sources = ByokProviderSources::default();
        let mut active_sources: Vec<String> = Vec::new();

        for spec in BUILTIN_AI_PROVIDERS {
            if let Some(secret_name) = spec.api_key_secret_name {
                let (ready, src) =
                    resolve_provider(spec.id, SecretKey::provider_api_key(secret_name));
                if src != "none" {
                    active_sources.push(src.clone());
                }
                providers.set(spec.id, ready);
                sources.set(spec.id, src);
            } else if let Some(local_src) = spec.local_default_source {
                providers.set(spec.id, true);
                sources.set(spec.id, local_src);
            } else {
                providers.set(spec.id, false);
                sources.set(spec.id, "none");
            }
        }

        let storage_mode = if active_sources.is_empty() {
            "memory".to_string()
        } else {
            let first = active_sources[0].as_str();
            if active_sources.iter().all(|s| s == first) {
                first.to_string()
            } else {
                "mixed".to_string()
            }
        };

        ByokStatus {
            providers,
            openai_compatible_base_url: self
                .session_byok
                .get_openai_compatible_base_url()
                .ok()
                .flatten(),
            storage_mode,
            session_storage_mode: "memory".to_string(),
            sources,
        }
    }

    /// Upserts or clears a volatile RAM BYOK key (and optional `openai_compatible` base URL).
    pub fn upsert_byok_key(
        &self,
        provider: &str,
        api_key: Option<&str>,
        base_url: Option<Option<&str>>,
    ) -> Result<ByokStatus, ApplicationError> {
        let provider_norm = provider.trim().to_ascii_lowercase();
        if byok_provider_secret_key(&provider_norm).is_none() {
            let expected: Vec<&str> = BUILTIN_AI_PROVIDERS
                .iter()
                .filter(|s| s.api_key_secret_name.is_some())
                .map(|s| s.id)
                .collect();
            return Err(ApplicationError::InvalidInput {
                code: "BYOK_INVALID_PROVIDER",
                message: format!(
                    "unsupported BYOK provider '{provider_norm}'; expected {}",
                    expected.join(" | ")
                ),
            });
        }
        let trimmed_key = api_key.map(str::trim).filter(|s| !s.is_empty());
        if provider_norm == "openai_compatible" {
            match base_url {
                Some(Some(raw_url)) if !raw_url.trim().is_empty() => {
                    let validated = self
                        .endpoint_validator
                        .normalize_and_validate_endpoint("openai_compatible", raw_url.trim())
                        .map_err(|err| ApplicationError::InvalidInput {
                            code: "BYOK_INVALID_URL",
                            message: err.message,
                        })?;
                    self.session_byok
                        .set_openai_compatible_base_url(Some(&validated))?;
                }
                Some(_) => self.session_byok.set_openai_compatible_base_url(None)?,
                None if trimmed_key.is_none() => {
                    self.session_byok.set_openai_compatible_base_url(None)?;
                }
                None => {}
            }
        }
        match trimmed_key {
            Some(k) => self
                .session_byok
                .set_session_provider_secret(&provider_norm, Some(&SecretString::new(k)))?,
            None => self
                .session_byok
                .delete_session_provider_secret(&provider_norm)?,
        }
        Ok(self.byok_status())
    }

    pub fn delete_byok_key(&self, provider: &str) -> Result<ByokStatus, ApplicationError> {
        self.upsert_byok_key(provider, None, None)
    }
}
