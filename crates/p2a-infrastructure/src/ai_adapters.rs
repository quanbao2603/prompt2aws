//! AI provider factory, probe, and RAM-only model profile store port implementations (`P0-6`, `P1-3`).

use std::sync::{Arc, RwLock};

use p2a_adapters::ai::probe::probe_ai_provider_with_policy;
use p2a_adapters::ai::{normalize_anthropic_endpoint, normalize_openai_compatible_endpoint};
use p2a_ports::{
    AiProbeRequest, AiProbeResponse, AiProviderBuildRequest, AiProviderFactoryPort, AiProviderPort,
    AiProviderProbePort, BoxFuture, CancellationCheck, ModelProfileStore, PortError,
    ReasoningEffort, SecretKey, SecretStore, SecretString, SessionModelProfile,
};
use p2a_security::{InMemorySecretStore, OutboundNetPolicy};

use crate::wiring::{build_ai_provider_extended_with_policy, wrap_profile_tuned_provider};

/// RAM-only `ModelProfileStore` backed by `InMemorySecretStore` (never written to SQLite/disk).
#[derive(Debug)]
pub struct InMemoryModelProfileStore {
    profiles: RwLock<Vec<SessionModelProfile>>,
    secrets: Arc<InMemorySecretStore>,
    volatile_session_secrets: Arc<InMemorySecretStore>,
    openai_compatible_base_url: RwLock<Option<String>>,
}

impl Default for InMemoryModelProfileStore {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryModelProfileStore {
    pub fn new() -> Self {
        Self {
            profiles: RwLock::new(Vec::new()),
            secrets: Arc::new(InMemorySecretStore::new()),
            volatile_session_secrets: Arc::new(InMemorySecretStore::new()),
            openai_compatible_base_url: RwLock::new(None),
        }
    }

    fn refresh_profile_flag(&self, mut profile: SessionModelProfile) -> SessionModelProfile {
        profile.has_api_key = self
            .secrets
            .get_secret(&SecretKey::session_model_profile_api_key(&profile.id))
            .ok()
            .flatten()
            .is_some();
        profile.storage_mode = p2a_ports::ModelStorageMode::Memory;
        profile.reasoning_effort = profile
            .reasoning_effort
            .filter(|e| *e != ReasoningEffort::Auto);
        profile
    }
}

impl ModelProfileStore for InMemoryModelProfileStore {
    fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, PortError> {
        let guard = self
            .profiles
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(guard
            .iter()
            .cloned()
            .map(|p| self.refresh_profile_flag(p))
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
        let mut guard = self
            .profiles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key = SecretKey::session_model_profile_api_key(&profile.id);
        if clear_api_key {
            self.secrets.delete_secret(&key)?;
        } else if let Some(secret) = api_key {
            self.secrets.set_secret(&key, secret)?;
        }
        let refreshed = self.refresh_profile_flag(profile);
        if let Some(existing) = guard.iter_mut().find(|p| p.id == refreshed.id) {
            *existing = refreshed.clone();
        } else {
            guard.push(refreshed.clone());
        }
        Ok(refreshed)
    }

    fn delete_profile(&self, profile_id: &str) -> Result<(), PortError> {
        let mut guard = self
            .profiles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(pos) = guard.iter().position(|p| p.id == profile_id) else {
            return Err(PortError::not_found(format!(
                "session model profile '{profile_id}' not found"
            )));
        };
        guard.remove(pos);
        let _ = self
            .secrets
            .delete_secret(&SecretKey::session_model_profile_api_key(profile_id));
        Ok(())
    }

    fn get_profile_with_secret(
        &self,
        profile_id: &str,
    ) -> Result<Option<(SessionModelProfile, Option<SecretString>)>, PortError> {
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
        let mut refreshed = found;
        refreshed.has_api_key = secret.is_some();
        Ok(Some((refreshed, secret)))
    }

    fn persistent_storage_mode(&self) -> p2a_ports::ModelStorageMode {
        p2a_ports::ModelStorageMode::Memory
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

pub(crate) fn protocol_secret_key(protocol: &str) -> Option<SecretKey> {
    match protocol.trim().to_ascii_lowercase().as_str() {
        "openai" => Some(SecretKey::openai_api_key()),
        "gemini" => Some(SecretKey::gemini_api_key()),
        "bedrock" => Some(SecretKey::bedrock_api_key()),
        "openai_compatible" => Some(SecretKey::openai_compatible_api_key()),
        "anthropic_compatible" => Some(SecretKey::anthropic_compatible_api_key()),
        _ => None,
    }
}

struct ScopedSingleKeySecretStore {
    expected_key: Option<SecretKey>,
    secret: Option<SecretString>,
    fallback: Option<Arc<dyn SecretStore>>,
}

impl SecretStore for ScopedSingleKeySecretStore {
    fn get_secret(&self, key: &SecretKey) -> Result<Option<SecretString>, PortError> {
        if let Some(ref expected) = self.expected_key {
            if key == expected {
                if let Some(ref secret) = self.secret {
                    return Ok(Some(secret.clone()));
                }
            }
        }
        if let Some(ref fallback) = self.fallback {
            return fallback.get_secret(key);
        }
        Ok(None)
    }

    fn set_secret(&self, _key: &SecretKey, _value: &SecretString) -> Result<(), PortError> {
        Err(PortError::not_supported(
            "scoped single-key secret store is read-only",
        ))
    }

    fn delete_secret(&self, _key: &SecretKey) -> Result<(), PortError> {
        Err(PortError::not_supported(
            "scoped single-key secret store is read-only",
        ))
    }
}

fn build_scoped_secret_store(
    protocol: &str,
    override_secret: Option<SecretString>,
    default_secrets: &Arc<dyn SecretStore>,
    allow_default_fallback: bool,
) -> Arc<dyn SecretStore> {
    Arc::new(ScopedSingleKeySecretStore {
        expected_key: protocol_secret_key(protocol),
        secret: override_secret,
        fallback: if allow_default_fallback {
            Some(Arc::clone(default_secrets))
        } else {
            None
        },
    })
}

/// Outbound `AiProviderFactoryPort` wiring concrete AI adapters with optional test SSRF override.
pub struct DefaultAiProviderFactory {
    default_secrets: Arc<dyn SecretStore>,
    policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
}

impl std::fmt::Debug for DefaultAiProviderFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DefaultAiProviderFactory").finish()
    }
}

impl DefaultAiProviderFactory {
    pub fn new(
        default_secrets: Arc<dyn SecretStore>,
        policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
    ) -> Self {
        Self {
            default_secrets,
            policy_override,
        }
    }

    fn active_policy_override(&self) -> Option<OutboundNetPolicy> {
        self.policy_override
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl AiProviderFactoryPort for DefaultAiProviderFactory {
    fn build_provider(
        &self,
        req: &AiProviderBuildRequest,
    ) -> Result<Arc<dyn AiProviderPort>, PortError> {
        let store = build_scoped_secret_store(
            &req.provider,
            req.api_key_override.clone(),
            &self.default_secrets,
            req.allow_default_secret_store,
        );
        let boxed = build_ai_provider_extended_with_policy(
            &req.provider,
            req.model.clone(),
            req.ollama_endpoint.clone(),
            req.custom_base_url.clone(),
            req.aws_region.clone(),
            store,
            self.active_policy_override(),
        )?;
        Ok(wrap_profile_tuned_provider(
            Arc::from(boxed),
            req.reasoning_effort,
            req.max_output_tokens,
        ))
    }

    fn normalize_and_validate_endpoint(
        &self,
        protocol: &str,
        raw_url: &str,
    ) -> Result<String, PortError> {
        let proto = protocol.trim().to_ascii_lowercase();
        let trimmed = raw_url.trim();
        let override_policy = self.active_policy_override();
        let compat_policy = override_policy
            .clone()
            .unwrap_or_else(OutboundNetPolicy::for_openai_compatible);

        let normalized = match proto.as_str() {
            "openai_compatible" => {
                let norm = normalize_openai_compatible_endpoint(trimmed);
                compat_policy
                    .validate_url(&norm)
                    .map_err(|e| PortError::policy_denied(e.to_string()))?;
                norm
            }
            "anthropic_compatible" => {
                let norm = normalize_anthropic_endpoint(trimmed);
                compat_policy
                    .validate_url(&norm)
                    .map_err(|e| PortError::policy_denied(e.to_string()))?;
                norm
            }
            "ollama" => {
                let ollama_policy =
                    override_policy.unwrap_or_else(OutboundNetPolicy::for_local_ollama);
                ollama_policy
                    .validate_url(trimmed)
                    .map_err(|e| PortError::policy_denied(e.to_string()))?;
                trimmed.to_string()
            }
            _ => {
                compat_policy
                    .validate_url(trimmed)
                    .map_err(|e| PortError::policy_denied(e.to_string()))?;
                trimmed.to_string()
            }
        };
        Ok(normalized)
    }
}

/// Outbound `AiProviderProbePort` executing bounded, redacted provider connectivity probes.
pub struct DefaultAiProviderProbe {
    default_secrets: Arc<dyn SecretStore>,
    policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
}

impl std::fmt::Debug for DefaultAiProviderProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DefaultAiProviderProbe").finish()
    }
}

impl DefaultAiProviderProbe {
    pub fn new(
        default_secrets: Arc<dyn SecretStore>,
        policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
    ) -> Self {
        Self {
            default_secrets,
            policy_override,
        }
    }
}

impl AiProviderProbePort for DefaultAiProviderProbe {
    fn probe_provider<'a>(
        &'a self,
        req: AiProbeRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiProbeResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let store = build_scoped_secret_store(
                &req.provider,
                req.api_key_override,
                &self.default_secrets,
                req.allow_default_secret_store,
            );
            let policy = self
                .policy_override
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            let res = probe_ai_provider_with_policy(
                &req.provider,
                req.model,
                req.ollama_endpoint,
                req.custom_base_url,
                req.aws_region,
                store,
                policy,
            )
            .await?;
            Ok(AiProbeResponse {
                provider: res.provider,
                ok: res.ok,
                status: res.status,
                message: res.message,
                latency_ms: res.latency_ms,
            })
        })
    }
}
