//! Bounded BYOK & local provider connectivity probe (`POST /api/v1/session/byok/test`).
//!
//! Strictly enforces SSRF policy, tiny bounded timeouts, zero retries, non-blocking secret
//! lookups, and redaction of all error payloads so API keys never leak into HTTP responses
//! or logs (`AGENTS.md` §7.3 & §15, `P1-6`, `P2-2`).

mod classify;
mod providers;

use std::sync::Arc;
use std::time::Instant;

use p2a_ports::{CancellationCheck, NeverCancelled, PortError, SecretKey, SecretStore};
use p2a_security::OutboundNetPolicy;

use crate::ai::anthropic_compatible::{
    normalize_anthropic_endpoint, DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT,
};
use crate::ai::openai_compatible::{
    normalize_openai_compatible_endpoint, DEFAULT_OPENAI_COMPATIBLE_ENDPOINT,
};

pub use classify::{
    build_tiny_probe_request, cloud_probe_http_cfg, AiProbeResult, CLOUD_PROBE_TIMEOUT_SECS,
    OLLAMA_PROBE_TIMEOUT_SECS,
};
use classify::{CompatibleProbeSpec, ProbeContext};
use providers::{
    probe_bedrock, probe_compatible_provider, probe_gemini, probe_ollama, probe_openai,
};

/// Runs a bounded connectivity test for the given AI provider without mutating any state.
pub async fn probe_ai_provider(
    provider: &str,
    model: Option<String>,
    ollama_endpoint: Option<String>,
    openai_compatible_base_url: Option<String>,
    aws_region: Option<String>,
    secret_store: Arc<dyn SecretStore>,
) -> Result<AiProbeResult, PortError> {
    probe_ai_provider_with_policy(
        provider,
        model,
        ollama_endpoint,
        openai_compatible_base_url,
        aws_region,
        secret_store,
        None,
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
    secret_store: Arc<dyn SecretStore>,
    policy_override: Option<OutboundNetPolicy>,
) -> Result<AiProbeResult, PortError> {
    probe_ai_provider_with_policy_and_cancel(
        provider,
        model,
        ollama_endpoint,
        openai_compatible_base_url,
        aws_region,
        secret_store,
        policy_override,
        &NeverCancelled,
    )
    .await
}

/// Runs a bounded connectivity test honoring both `OutboundNetPolicy` override and `cancel` (`CORE-P0-3`).
#[allow(clippy::too_many_arguments)]
pub async fn probe_ai_provider_with_policy_and_cancel(
    provider: &str,
    model: Option<String>,
    ollama_endpoint: Option<String>,
    openai_compatible_base_url: Option<String>,
    aws_region: Option<String>,
    secret_store: Arc<dyn SecretStore>,
    policy_override: Option<OutboundNetPolicy>,
    cancel: &dyn CancellationCheck,
) -> Result<AiProbeResult, PortError> {
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }
    let ctx = ProbeContext {
        model,
        secret_store,
        policy_override,
        cancel,
        started: Instant::now(),
    };
    match provider.trim().to_ascii_lowercase().as_str() {
        "mock" => Ok(ctx.result(
            "mock",
            true,
            "connected",
            "Offline deterministic mock provider is ready.",
        )),
        "ollama" => probe_ollama(&ctx, ollama_endpoint.as_deref()).await,
        "openai" => probe_openai(&ctx).await,
        "gemini" => probe_gemini(&ctx).await,
        "openai_compatible" => {
            probe_compatible_provider(
                &ctx,
                CompatibleProbeSpec {
                    provider: "openai_compatible",
                    connected_prefix: "Connected to OpenAI-compatible endpoint",
                    missing_key_message: "OpenAI-compatible API key is not configured.",
                    secret_key: SecretKey::openai_compatible_api_key(),
                    raw_base_url: openai_compatible_base_url.as_deref(),
                    default_endpoint: DEFAULT_OPENAI_COMPATIBLE_ENDPOINT,
                    normalize_fn: normalize_openai_compatible_endpoint,
                },
            )
            .await
        }
        "anthropic_compatible" => {
            probe_compatible_provider(
                &ctx,
                CompatibleProbeSpec {
                    provider: "anthropic_compatible",
                    connected_prefix: "Connected to Anthropic-compatible endpoint",
                    missing_key_message: "Anthropic-compatible API key is not configured.",
                    secret_key: SecretKey::anthropic_compatible_api_key(),
                    raw_base_url: openai_compatible_base_url.as_deref(),
                    default_endpoint: DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT,
                    normalize_fn: normalize_anthropic_endpoint,
                },
            )
            .await
        }
        "bedrock" => probe_bedrock(&ctx, aws_region).await,
        other => Err(PortError::not_supported(format!(
            "unsupported AI provider '{other}'; expected mock | ollama | openai | gemini | bedrock | openai_compatible | anthropic_compatible"
        ))),
    }
}
