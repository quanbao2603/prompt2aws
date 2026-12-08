//! Volatile RAM session BYOK status, upsert, and delete lifecycle for `ModelProfileService`
//! (`F-R17-07`).

use p2a_ports::{SecretKey, SecretString};

use crate::model_profile_service::ModelProfileService;
use crate::model_profile_types::{
    byok_provider_secret_key, ByokProviderReadiness, ByokProviderSources, ByokStatus,
};
use crate::ApplicationError;

impl ModelProfileService {
    /// Reports boolean configuration status and active storage source per provider without EVER
    /// exposing secret values.
    pub fn byok_status(&self) -> ByokStatus {
        let resolve_provider = |provider: &str, key: SecretKey| -> (bool, String) {
            if self
                .store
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
                        self.store.persistent_storage_mode().as_str().to_string(),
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
                    self.store.persistent_storage_mode().as_str().to_string(),
                );
            }
            (false, "none".to_string())
        };

        let (openai, openai_src) = resolve_provider("openai", SecretKey::openai_api_key());
        let (gemini, gemini_src) = resolve_provider("gemini", SecretKey::gemini_api_key());
        let (bedrock, bedrock_src) = resolve_provider("bedrock", SecretKey::bedrock_api_key());
        let (openai_compatible, openai_compat_src) =
            resolve_provider("openai_compatible", SecretKey::openai_compatible_api_key());
        let (anthropic_compatible, anthropic_compat_src) = resolve_provider(
            "anthropic_compatible",
            SecretKey::anthropic_compatible_api_key(),
        );

        let active_sources: Vec<&str> = [
            openai_src.as_str(),
            gemini_src.as_str(),
            bedrock_src.as_str(),
            openai_compat_src.as_str(),
            anthropic_compat_src.as_str(),
        ]
        .into_iter()
        .filter(|s| *s != "none")
        .collect();
        let storage_mode = if active_sources.is_empty() {
            "memory".to_string()
        } else {
            let first = active_sources[0];
            if active_sources.iter().all(|s| *s == first) {
                first.to_string()
            } else {
                "mixed".to_string()
            }
        };

        ByokStatus {
            providers: ByokProviderReadiness {
                openai,
                gemini,
                bedrock,
                openai_compatible,
                anthropic_compatible,
                ollama: true,
                mock: true,
            },
            openai_compatible_base_url: self.store.get_openai_compatible_base_url().ok().flatten(),
            storage_mode,
            session_storage_mode: "memory".to_string(),
            sources: ByokProviderSources {
                openai: openai_src,
                gemini: gemini_src,
                bedrock: bedrock_src,
                openai_compatible: openai_compat_src,
                anthropic_compatible: anthropic_compat_src,
                ollama: "local".to_string(),
                mock: "local".to_string(),
            },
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
            return Err(ApplicationError::InvalidInput {
                code: "BYOK_INVALID_PROVIDER",
                message: format!(
                    "unsupported BYOK provider '{provider_norm}'; expected openai | gemini | bedrock | openai_compatible | anthropic_compatible"
                ),
            });
        }
        let trimmed_key = api_key.map(str::trim).filter(|s| !s.is_empty());
        if provider_norm == "openai_compatible" {
            match base_url {
                Some(Some(raw_url)) if !raw_url.trim().is_empty() => {
                    let validated = self
                        .factory
                        .normalize_and_validate_endpoint("openai_compatible", raw_url.trim())
                        .map_err(|err| ApplicationError::InvalidInput {
                            code: "BYOK_INVALID_URL",
                            message: err.message,
                        })?;
                    self.store
                        .set_openai_compatible_base_url(Some(&validated))?;
                }
                Some(_) => self.store.set_openai_compatible_base_url(None)?,
                None if trimmed_key.is_none() => {
                    self.store.set_openai_compatible_base_url(None)?;
                }
                None => {}
            }
        }
        match trimmed_key {
            Some(k) => self
                .store
                .set_session_provider_secret(&provider_norm, Some(&SecretString::new(k)))?,
            None => self.store.delete_session_provider_secret(&provider_norm)?,
        }
        Ok(self.byok_status())
    }

    pub fn delete_byok_key(&self, provider: &str) -> Result<ByokStatus, ApplicationError> {
        self.upsert_byok_key(provider, None, None)
    }
}
