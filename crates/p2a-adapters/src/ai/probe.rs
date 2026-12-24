//! Bounded AI provider connectivity probe and factory/validator adapters (`S3-4`).

use std::sync::{Arc, RwLock};
use std::time::Instant;

use p2a_ports::{
    builtin_ai_provider_secret_key, AiProbeRequest, AiProbeResponse, AiProviderBuildRequest,
    AiProviderFactoryPort, AiProviderPort, AiProviderProbePort, BoxFuture, CancellationCheck,
    EndpointUrlValidatorPort, NeverCancelled, PortError, SecretKey, SecretReader, SecretString,
    AI_PROVIDER_OPTION_AWS_REGION,
};
use p2a_security::{OutboundNetPolicy, ScopedSingleKeySecretStore};

use super::registry::AiFactoryBuildArgs;
use super::registry_builtins::default_ai_provider_registry;
use crate::shared::http_transport::AiHttpConfig;

pub use super::capabilities::{build_probe_request_with_effort, build_tiny_probe_request};
pub use super::probe_handlers::{
    cloud_probe_http_cfg, CLOUD_PROBE_MAX_RETRIES, CLOUD_PROBE_OVERALL_DEADLINE_SECS,
    CLOUD_PROBE_TIMEOUT_SECS, OLLAMA_PROBE_TIMEOUT_SECS,
};
pub use super::registry::{AiProbeOptions, AiProbeResult, ProbeContext};

/// Runs a bounded connectivity test for the given AI provider without mutating any state.
pub async fn probe_ai_provider(
    provider: &str,
    model: Option<String>,
    ollama_endpoint: Option<String>,
    openai_compatible_base_url: Option<String>,
    aws_region: Option<String>,
    secret_store: Arc<dyn SecretReader>,
) -> Result<AiProbeResult, PortError> {
    probe_ai_provider_with_options(
        AiProbeOptions {
            provider,
            model,
            ollama_endpoint,
            openai_compatible_base_url,
            aws_region,
            secret_store,
            policy_override: None,
            reasoning_effort: None,
        },
        &NeverCancelled,
    )
    .await
}

/// Runs a bounded connectivity test with an optional explicit `OutboundNetPolicy` override
/// (e.g., `OutboundNetPolicy::for_loopback_test(port)` for offline loopback contract tests).
pub async fn probe_ai_provider_with_policy(
    provider: &str,
    model: Option<String>,
    ollama_endpoint: Option<String>,
    openai_compatible_base_url: Option<String>,
    aws_region: Option<String>,
    secret_store: Arc<dyn SecretReader>,
    policy_override: Option<OutboundNetPolicy>,
) -> Result<AiProbeResult, PortError> {
    probe_ai_provider_with_options(
        AiProbeOptions {
            provider,
            model,
            ollama_endpoint,
            openai_compatible_base_url,
            aws_region,
            secret_store,
            policy_override,
            reasoning_effort: None,
        },
        &NeverCancelled,
    )
    .await
}

/// Runs a bounded connectivity test honoring both `OutboundNetPolicy` override and `cancel` (`CORE-P0-3`).
pub async fn probe_ai_provider_with_options(
    opts: AiProbeOptions<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<AiProbeResult, PortError> {
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }
    let ctx = ProbeContext {
        model: opts.model.clone(),
        reasoning_effort: opts.reasoning_effort,
        secret_store: Arc::clone(&opts.secret_store),
        policy_override: opts.policy_override.clone(),
        cancel,
        started: Instant::now(),
    };
    let reg = default_ai_provider_registry();
    let trimmed_provider = opts.provider.trim();
    let desc = (!trimmed_provider.is_empty())
        .then(|| reg.get(trimmed_provider))
        .flatten();
    let Some(desc) = desc else {
        return Err(PortError::not_supported(format!(
            "unsupported AI provider '{}'; expected {}",
            trimmed_provider.to_ascii_lowercase(),
            reg.supported_ids_label()
        )));
    };
    (desc.probe)(desc, &ctx, &opts).await
}

fn provider_secret_key(protocol: &str) -> Option<SecretKey> {
    builtin_ai_provider_secret_key(protocol)
}

fn build_scoped_secret_store(
    protocol: &str,
    override_secret: Option<SecretString>,
    default_secrets: &Arc<dyn SecretReader>,
    allow_default_fallback: bool,
) -> Arc<dyn SecretReader> {
    Arc::new(ScopedSingleKeySecretStore::new(
        provider_secret_key(protocol),
        override_secret,
        allow_default_fallback.then(|| Arc::clone(default_secrets)),
    ))
}

/// Normalizes a raw AI provider endpoint and validates it against SSRF `OutboundNetPolicy`.
pub fn normalize_and_validate_ai_endpoint(
    protocol: &str,
    raw_url: &str,
    policy_override: Option<&OutboundNetPolicy>,
) -> Result<String, PortError> {
    let trimmed = raw_url.trim();
    let reg = default_ai_provider_registry();
    let (normalized, policy) = match reg.get(protocol) {
        Some(desc) => {
            let norm = match (desc.supports_custom_endpoint, desc.normalize_endpoint) {
                (true, Some(norm_fn)) => norm_fn(trimmed),
                _ => trimmed.to_string(),
            };
            let policy = policy_override
                .cloned()
                .unwrap_or_else(desc.default_net_policy);
            (norm, policy)
        }
        None => {
            let policy = policy_override
                .cloned()
                .unwrap_or_else(OutboundNetPolicy::for_openai_compatible);
            (trimmed.to_string(), policy)
        }
    };
    policy
        .validate_url(&normalized)
        .map_err(|e| PortError::policy_denied(e.to_string()))?;
    Ok(normalized)
}

/// Constructs an [`AiProviderPort`] adapter with optional endpoint, region, and SSRF policy override.
pub fn build_ai_provider_extended_with_policy(
    provider: &str,
    model: Option<String>,
    endpoint_override: Option<String>,
    aws_region: Option<String>,
    secret_store: Arc<dyn SecretReader>,
    policy_override: Option<OutboundNetPolicy>,
) -> Result<Box<dyn AiProviderPort>, PortError> {
    let reg = default_ai_provider_registry();
    let Some(desc) = reg.get(provider) else {
        return Err(PortError::not_supported(format!(
            "unsupported AI provider '{provider}'; expected {}",
            reg.supported_ids_label()
        )));
    };
    (desc.factory)(&AiFactoryBuildArgs {
        model,
        endpoint_override,
        aws_region,
        secret_store,
        http_cfg: AiHttpConfig::default(),
        policy_override,
    })
}

/// Outbound `AiProviderFactoryPort` wiring concrete AI adapters with optional test SSRF override.
pub struct DefaultAiProviderFactory {
    default_secrets: Arc<dyn SecretReader>,
    policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
}

impl std::fmt::Debug for DefaultAiProviderFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DefaultAiProviderFactory").finish()
    }
}

impl DefaultAiProviderFactory {
    pub fn new(
        default_secrets: Arc<dyn SecretReader>,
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
        let aws_region = req
            .provider_options
            .get(AI_PROVIDER_OPTION_AWS_REGION)
            .cloned();
        let boxed = build_ai_provider_extended_with_policy(
            &req.provider,
            req.model.clone(),
            req.endpoint_override.clone(),
            aws_region,
            store,
            self.active_policy_override(),
        )?;
        Ok(Arc::from(boxed))
    }
}

impl EndpointUrlValidatorPort for DefaultAiProviderFactory {
    fn normalize_and_validate_endpoint(
        &self,
        protocol: &str,
        raw_url: &str,
    ) -> Result<String, PortError> {
        let override_policy = self.active_policy_override();
        normalize_and_validate_ai_endpoint(protocol, raw_url, override_policy.as_ref())
    }
}

/// Outbound `AiProviderProbePort` executing bounded, redacted provider connectivity probes.
pub struct DefaultAiProviderProbe {
    default_secrets: Arc<dyn SecretReader>,
    policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
}

impl std::fmt::Debug for DefaultAiProviderProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DefaultAiProviderProbe").finish()
    }
}

impl DefaultAiProviderProbe {
    pub fn new(
        default_secrets: Arc<dyn SecretReader>,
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
            let norm_provider = req.provider.trim().to_ascii_lowercase();
            let ollama_endpoint = (norm_provider == "ollama")
                .then(|| req.endpoint_override.clone())
                .flatten();
            let custom_base_url = (norm_provider != "ollama")
                .then(|| req.endpoint_override.clone())
                .flatten();
            let aws_region = req
                .provider_options
                .get(AI_PROVIDER_OPTION_AWS_REGION)
                .cloned();
            let res = probe_ai_provider_with_options(
                AiProbeOptions {
                    provider: &req.provider,
                    model: req.model,
                    ollama_endpoint,
                    openai_compatible_base_url: custom_base_url,
                    aws_region,
                    secret_store: store,
                    policy_override: policy,
                    reasoning_effort: req.reasoning_effort,
                },
                cancel,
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
