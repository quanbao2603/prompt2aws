//! Bounded BYOK & local provider connectivity probe (`POST /api/v1/session/byok/test`).
//!
//! Strictly enforces SSRF policy, tiny bounded timeouts, zero retries, non-blocking secret
//! lookups, and redaction of all error payloads so API keys never leak into HTTP responses
//! or logs (`AGENTS.md` §7.3 & §15, `P1-6`, `P2-2`).

mod classify;
mod providers;

use std::sync::Arc;
use std::time::Instant;

use p2a_ports::{CancellationCheck, NeverCancelled, PortError, SecretReader};
use p2a_security::OutboundNetPolicy;

use crate::ai::registry::AiProviderRegistry;
pub use classify::{
    build_tiny_probe_request, cloud_probe_http_cfg, AiProbeResult, ProbeContext,
    CLOUD_PROBE_TIMEOUT_SECS, OLLAMA_PROBE_TIMEOUT_SECS,
};
pub(crate) use providers::{
    probe_bedrock_descriptor, probe_cloud_api_descriptor, probe_compatible_descriptor,
    probe_mock_descriptor, probe_ollama_descriptor,
};

/// Options for [`probe_ai_provider_with_options`].
pub struct AiProbeOptions<'a> {
    pub provider: &'a str,
    pub model: Option<String>,
    pub ollama_endpoint: Option<String>,
    pub openai_compatible_base_url: Option<String>,
    pub aws_region: Option<String>,
    pub secret_store: Arc<dyn SecretReader>,
    pub policy_override: Option<OutboundNetPolicy>,
}

impl std::fmt::Debug for AiProbeOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiProbeOptions")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("ollama_endpoint", &self.ollama_endpoint)
            .field(
                "openai_compatible_base_url",
                &self.openai_compatible_base_url,
            )
            .field("aws_region", &self.aws_region)
            .field("has_policy_override", &self.policy_override.is_some())
            .finish_non_exhaustive()
    }
}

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
        secret_store: Arc::clone(&opts.secret_store),
        policy_override: opts.policy_override.clone(),
        cancel,
        started: Instant::now(),
    };
    let reg = AiProviderRegistry::default_registry();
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
