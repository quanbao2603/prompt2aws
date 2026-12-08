//! Session custom AI model profile & BYOK lifecycle use-case service (`P0-6`, `P1-3`).
//!
//! Encapsulates ALL BYOK / session custom model business rules strictly through `p2a-ports`
//! traits — zero Tokio, HTTP, or OS dependencies (pure core).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use p2a_ports::{
    AiProbeRequest, AiProbeResponse, AiProviderBuildRequest, AiProviderFactoryPort,
    AiProviderProbePort, CancellationCheck, ModelProfileStore, PortErrorCategory, SecretKey,
    SecretStore, SecretString, SessionModelProfile, WorkspaceLeaseGuard, WorkspaceLeasePort,
    DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};

pub use crate::model_profile_types::{
    byok_provider_secret_key, is_supported_model_protocol, ByokProviderReadiness,
    ByokProviderSources, ByokStatus, ProbeModelRequest, ResolveAiProviderRequest,
    ResolvedAiProvider, SaveModelProfileRequest,
};
use crate::ApplicationError;

/// Pure application service orchestrating custom model profiles, volatile BYOK keys,
/// bounded provider probing, and AI provider construction through hexagonal ports.
pub struct ModelProfileService {
    store: Arc<dyn ModelProfileStore>,
    factory: Arc<dyn AiProviderFactoryPort>,
    probe: Arc<dyn AiProviderProbePort>,
    default_secrets: Arc<dyn SecretStore>,
    persistent_only_secrets: Option<Arc<dyn SecretStore>>,
    env_secrets: Option<Arc<dyn SecretStore>>,
    workspace_lease: Option<Arc<dyn WorkspaceLeasePort>>,
    id_counter: AtomicU64,
}

impl std::fmt::Debug for ModelProfileService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelProfileService").finish()
    }
}

impl ModelProfileService {
    pub fn new(
        store: Arc<dyn ModelProfileStore>,
        factory: Arc<dyn AiProviderFactoryPort>,
        probe: Arc<dyn AiProviderProbePort>,
        default_secrets: Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            store,
            factory,
            probe,
            default_secrets,
            persistent_only_secrets: None,
            env_secrets: None,
            workspace_lease: None,
            id_counter: AtomicU64::new(0),
        }
    }

    pub fn with_workspace_lease(mut self, lease: Arc<dyn WorkspaceLeasePort>) -> Self {
        self.workspace_lease = Some(lease);
        self
    }

    fn acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<WorkspaceLeaseGuard>, ApplicationError> {
        match self.workspace_lease.as_deref() {
            Some(lease) => lease
                .try_acquire_write_lease(owner, now_epoch_secs, DEFAULT_WORKSPACE_LEASE_TTL_SECS)
                .map(Some)
                .map_err(ApplicationError::Port),
            None => Ok(None),
        }
    }

    pub fn with_byok_source_stores(
        mut self,
        persistent_only_secrets: Arc<dyn SecretStore>,
        env_secrets: Arc<dyn SecretStore>,
    ) -> Self {
        self.persistent_only_secrets = Some(persistent_only_secrets);
        self.env_secrets = Some(env_secrets);
        self
    }

    pub fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, ApplicationError> {
        self.store.list_profiles().map_err(ApplicationError::Port)
    }

    pub fn get_profile(
        &self,
        profile_id: &str,
    ) -> Result<Option<SessionModelProfile>, ApplicationError> {
        let found = self
            .store
            .get_profile_with_secret(profile_id.trim())
            .map_err(ApplicationError::Port)?;
        Ok(found.map(|(profile, _)| profile))
    }

    /// Validates, SSRF-checks & normalizes endpoints, and upserts a custom model profile.
    pub fn save_profile(
        &self,
        req: SaveModelProfileRequest,
        now_epoch_millis: u64,
    ) -> Result<(SessionModelProfile, Vec<SessionModelProfile>), ApplicationError> {
        let _lease = self.acquire_write_lease("model_profile", now_epoch_millis / 1000)?;
        let proto = req.protocol.trim().to_ascii_lowercase();
        if !is_supported_model_protocol(&proto) {
            return Err(ApplicationError::InvalidInput {
                code: "MODEL_INVALID_PROTOCOL",
                message: format!(
                    "unsupported model protocol '{proto}'; expected openai | gemini | bedrock | ollama | openai_compatible | anthropic_compatible"
                ),
            });
        }
        let clean_model = req.model_id.trim();
        if clean_model.is_empty() || clean_model.len() > 256 {
            return Err(ApplicationError::InvalidInput {
                code: "MODEL_INVALID_ID",
                message: "model_id must be non-empty and at most 256 characters".to_string(),
            });
        }
        let preset_trimmed = req.provider_preset.trim();
        let clean_preset = if preset_trimmed.is_empty() {
            proto.clone()
        } else if preset_trimmed.len() > 128 {
            return Err(ApplicationError::InvalidInput {
                code: "MODEL_INVALID_PRESET",
                message: "provider_preset must be at most 128 characters".to_string(),
            });
        } else {
            preset_trimmed.to_string()
        };

        let normalized_url = match trim_opt(req.base_url.as_deref()) {
            Some(raw) => Some(
                self.factory
                    .normalize_and_validate_endpoint(&proto, raw)
                    .map_err(|err| ApplicationError::InvalidInput {
                        code: "MODEL_INVALID_URL",
                        message: err.message,
                    })?,
            ),
            None => None,
        };

        let profile_id = match trim_opt(req.id.as_deref()) {
            Some(explicit) => {
                if !is_valid_model_profile_id(explicit) {
                    return Err(ApplicationError::InvalidInput {
                        code: "MODEL_INVALID_PROFILE_ID",
                        message: "profile id must be 1..=128 ASCII alphanumeric, '_', '-', or '.' characters without '..'".to_string(),
                    });
                }
                explicit.to_string()
            }
            None => format!(
                "model_{now_epoch_millis}_{}",
                self.id_counter.fetch_add(1, Ordering::Relaxed) + 1
            ),
        };

        let secret = if req.clear_api_key {
            None
        } else {
            trim_opt(req.api_key.as_deref()).map(SecretString::new)
        };

        let profile = SessionModelProfile {
            id: profile_id,
            provider_preset: clean_preset,
            protocol: proto,
            model_id: clean_model.to_string(),
            base_url: normalized_url,
            has_api_key: secret.is_some(),
            storage_mode: self.store.persistent_storage_mode(),
        };
        let saved = self
            .store
            .save_profile_with_clear(profile, secret.as_ref(), req.clear_api_key)
            .map_err(ApplicationError::Port)?;
        let all = self.store.list_profiles().map_err(ApplicationError::Port)?;
        Ok((saved, all))
    }

    /// Removes a custom model profile and wipes its secret; returns remaining profiles.
    pub fn delete_profile(
        &self,
        profile_id: &str,
    ) -> Result<Vec<SessionModelProfile>, ApplicationError> {
        let _lease = self.acquire_write_lease("model_profile", 0)?;
        let trimmed = profile_id.trim();
        if !is_valid_model_profile_id(trimmed) {
            return Err(ApplicationError::InvalidInput {
                code: "MODEL_INVALID_PROFILE_ID",
                message: "profile id must be 1..=128 ASCII alphanumeric, '_', '-', or '.' characters without '..'".to_string(),
            });
        }
        self.store.delete_profile(trimmed).map_err(|err| {
            if err.category == PortErrorCategory::NotFound {
                ApplicationError::NotFound {
                    code: "MODEL_NOT_FOUND",
                    message: format!("session model profile '{trimmed}' not found"),
                }
            } else {
                ApplicationError::Port(err)
            }
        })?;
        self.store.list_profiles().map_err(ApplicationError::Port)
    }

    /// Reports boolean configuration status and active storage source per provider without EVER exposing secret values.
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

    /// Runs a bounded connectivity probe against a saved profile, inline config, or legacy BYOK.
    pub async fn probe_provider(
        &self,
        req: ProbeModelRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<AiProbeResponse, ApplicationError> {
        let inline_key = trim_opt(req.inline_api_key.as_deref()).map(SecretString::new);
        let inline_model = trim_opt(req.model_id.as_deref()).map(str::to_string);
        let inline_url = trim_opt(req.base_url.as_deref()).map(str::to_string);

        let (protocol, model, base_url, api_key_override, allow_default) =
            if let Some(pid) = trim_opt(req.profile_id.as_deref()) {
                let Some((profile, stored)) = self.store.get_profile_with_secret(pid)? else {
                    return Err(ApplicationError::NotFound {
                        code: "MODEL_NOT_FOUND",
                        message: format!("session model profile '{pid}' not found"),
                    });
                };
                let proto = trim_opt(Some(&req.protocol_or_provider))
                    .map(str::to_ascii_lowercase)
                    .unwrap_or(profile.protocol);
                (
                    proto,
                    inline_model.or(Some(profile.model_id)),
                    inline_url.or(profile.base_url),
                    inline_key.or(stored),
                    false,
                )
            } else if req.use_session_byok_fallback {
                let proto = req.protocol_or_provider.trim().to_ascii_lowercase();
                let url = inline_url.or_else(|| {
                    (proto == "openai_compatible")
                        .then(|| self.store.get_openai_compatible_base_url().ok().flatten())
                        .flatten()
                });
                let sec = inline_key.or_else(|| {
                    self.store
                        .get_session_provider_secret(&proto)
                        .ok()
                        .flatten()
                });
                (proto, inline_model, url, sec, true)
            } else {
                (
                    req.protocol_or_provider.trim().to_ascii_lowercase(),
                    inline_model,
                    inline_url,
                    inline_key,
                    false,
                )
            };

        let (ollama_endpoint, custom_base_url) = if protocol == "ollama" {
            (base_url, None)
        } else {
            (None, base_url)
        };
        self.probe
            .probe_provider(
                AiProbeRequest {
                    provider: protocol,
                    model,
                    ollama_endpoint,
                    custom_base_url,
                    aws_region: req.aws_region,
                    api_key_override,
                    allow_default_secret_store: allow_default,
                },
                cancel,
            )
            .await
            .map_err(ApplicationError::Port)
    }

    /// Resolves `AiProviderPort` + effective model for AI generate/patch requests.
    pub fn resolve_provider_for_request(
        &self,
        req: ResolveAiProviderRequest,
    ) -> Result<ResolvedAiProvider, ApplicationError> {
        if let Some(pid) = trim_opt(req.model_profile_id.as_deref()) {
            let Some((profile, secret)) = self.store.get_profile_with_secret(pid)? else {
                return Err(ApplicationError::NotFound {
                    code: "MODEL_NOT_FOUND",
                    message: format!("session model profile '{pid}' not found"),
                });
            };
            let effective_model = req
                .model
                .filter(|m| !m.trim().is_empty())
                .or_else(|| Some(profile.model_id.clone()));
            let (ollama_endpoint, custom_base_url) = if profile.protocol == "ollama" {
                (profile.base_url.or(req.ollama_endpoint), None)
            } else {
                (None, profile.base_url.or(req.custom_base_url))
            };
            let provider = self.factory.build_provider(&AiProviderBuildRequest {
                provider: profile.protocol,
                model: effective_model.clone(),
                ollama_endpoint,
                custom_base_url,
                aws_region: req.aws_region,
                api_key_override: secret,
                allow_default_secret_store: true,
            })?;
            return Ok(ResolvedAiProvider {
                provider,
                effective_model,
            });
        }

        let provider_name = trim_opt(req.provider.as_deref()).unwrap_or("mock");
        let session_secret = self
            .store
            .get_session_provider_secret(provider_name)
            .ok()
            .flatten();
        let custom_base_url = req.custom_base_url.or_else(|| {
            provider_name
                .eq_ignore_ascii_case("openai_compatible")
                .then(|| self.store.get_openai_compatible_base_url().ok().flatten())
                .flatten()
        });
        let provider = self.factory.build_provider(&AiProviderBuildRequest {
            provider: provider_name.to_string(),
            model: req.model.clone(),
            ollama_endpoint: req.ollama_endpoint,
            custom_base_url,
            aws_region: req.aws_region,
            api_key_override: session_secret,
            allow_default_secret_store: true,
        })?;
        Ok(ResolvedAiProvider {
            provider,
            effective_model: req.model,
        })
    }
}

fn trim_opt(val: Option<&str>) -> Option<&str> {
    val.map(str::trim).filter(|s| !s.is_empty())
}

fn is_valid_model_profile_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.contains("..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}
