//! Bounded BYOK & local provider connectivity probe (`POST /api/v1/session/byok/test`).
//!
//! Strictly enforces SSRF policy, tiny bounded timeouts, zero retries, and redaction of all
//! error payloads so API keys never leak into HTTP responses or logs (`AGENTS.md` §7.3 & §15).

use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_ports::{
    AiCompletionRequest, AiProviderPort, NeverCancelled, PortError, PortErrorCategory, SecretKey,
    SecretStore,
};
use p2a_security::{OutboundNetPolicy, Redactor};
use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};

use crate::ai::anthropic_compatible::{
    normalize_anthropic_endpoint, AnthropicCompatibleAdapter, DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT,
};
use crate::ai::common::{build_http_client, get_bounded, AiHttpConfig};
use crate::ai::gemini::GeminiAdapter;
use crate::ai::openai::OpenAiAdapter;
use crate::ai::openai_compatible::{
    normalize_openai_compatible_endpoint, OpenAiCompatibleAdapter,
    DEFAULT_OPENAI_COMPATIBLE_ENDPOINT,
};

pub const OLLAMA_PROBE_TIMEOUT_SECS: u64 = 3;
pub const CLOUD_PROBE_TIMEOUT_SECS: u64 = 10;
const PROBE_MAX_RESPONSE_BYTES: usize = 256 * 1024;
const DEFAULT_OLLAMA_TAGS_URL: &str = "http://127.0.0.1:11434/api/tags";

/// Machine-readable connectivity probe result returned by `/api/v1/session/byok/test`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiProbeResult {
    pub provider: String,
    pub ok: bool,
    /// `"connected" | "missing_key" | "unreachable" | "auth_failed" | "invalid_url"`
    pub status: String,
    pub message: String,
    pub latency_ms: u64,
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn redact_message(raw: &str) -> String {
    let redactor = Redactor::new();
    let (clean, _) = redactor.redact_text(raw);
    clean
}

fn classify_probe_error(provider: &str, err: &PortError, started: Instant) -> AiProbeResult {
    let status = match err.category {
        PortErrorCategory::Auth => "auth_failed",
        PortErrorCategory::NotConfigured => "missing_key",
        PortErrorCategory::PolicyDenied => "invalid_url",
        _ => "unreachable",
    };
    AiProbeResult {
        provider: provider.to_string(),
        ok: false,
        status: status.to_string(),
        message: redact_message(&err.message),
        latency_ms: elapsed_ms(started),
    }
}

fn build_tiny_probe_request(provider: &str, model: Option<String>) -> AiCompletionRequest {
    AiCompletionRequest {
        request_id: format!("probe-{provider}"),
        model: model.filter(|m| !m.trim().is_empty()),
        system_prompt: "Reply with OK.".to_string(),
        user_prompt: "ping".to_string(),
        max_output_tokens: 16,
        temperature_tenths: 0,
        expect_json: false,
        image_attachments: Vec::new(),
    }
}

fn derive_ollama_tags_url(ollama_endpoint: Option<&str>) -> String {
    let Some(raw) = ollama_endpoint.map(str::trim).filter(|s| !s.is_empty()) else {
        return DEFAULT_OLLAMA_TAGS_URL.to_string();
    };
    if raw.ends_with("/api/tags") {
        return raw.to_string();
    }
    if let Some(prefix) = raw.strip_suffix("/api/chat") {
        return format!("{prefix}/api/tags");
    }
    if let Some(prefix) = raw.strip_suffix("/api/generate") {
        return format!("{prefix}/api/tags");
    }
    format!("{}/api/tags", raw.trim_end_matches('/'))
}

/// Runs a bounded connectivity test for the given AI provider without mutating any state.
pub async fn probe_ai_provider(
    provider: &str,
    model: Option<String>,
    ollama_endpoint: Option<String>,
    openai_compatible_base_url: Option<String>,
    aws_region: Option<String>,
    secret_store: Arc<dyn SecretStore>,
) -> Result<AiProbeResult, PortError> {
    let started = Instant::now();
    let normalized = provider.trim().to_ascii_lowercase();

    match normalized.as_str() {
        "mock" => Ok(AiProbeResult {
            provider: "mock".to_string(),
            ok: true,
            status: "connected".to_string(),
            message: "Offline deterministic mock provider is ready.".to_string(),
            latency_ms: elapsed_ms(started),
        }),
        "ollama" => {
            let tags_url = derive_ollama_tags_url(ollama_endpoint.as_deref());
            let policy = OutboundNetPolicy::for_local_ollama();
            if let Err(err) = policy.validate_url(&tags_url) {
                return Ok(AiProbeResult {
                    provider: "ollama".to_string(),
                    ok: false,
                    status: "invalid_url".to_string(),
                    message: redact_message(&err.to_string()),
                    latency_ms: elapsed_ms(started),
                });
            }
            let cfg = AiHttpConfig {
                connect_timeout: Duration::from_secs(OLLAMA_PROBE_TIMEOUT_SECS),
                total_timeout: Duration::from_secs(OLLAMA_PROBE_TIMEOUT_SECS),
                max_retries: 0,
                max_response_bytes: PROBE_MAX_RESPONSE_BYTES,
            };
            let client = build_http_client(&cfg)?;
            match get_bounded(
                "ollama",
                &client,
                &policy,
                &cfg,
                &tags_url,
                HeaderMap::new(),
                &NeverCancelled,
            )
            .await
            {
                Ok(body) => {
                    let count = serde_json::from_str::<serde_json::Value>(&body)
                        .ok()
                        .and_then(|v| v.get("models").and_then(|m| m.as_array()).map(Vec::len));
                    let msg = match count {
                        Some(n) => format!("Connected to local Ollama ({n} model(s) available)."),
                        None => "Connected to local Ollama server.".to_string(),
                    };
                    Ok(AiProbeResult {
                        provider: "ollama".to_string(),
                        ok: true,
                        status: "connected".to_string(),
                        message: msg,
                        latency_ms: elapsed_ms(started),
                    })
                }
                Err(err) => Ok(classify_probe_error("ollama", &err, started)),
            }
        }
        "openai" => {
            let has_key = secret_store
                .get_secret(&SecretKey::openai_api_key())?
                .is_some();
            if !has_key {
                return Ok(AiProbeResult {
                    provider: "openai".to_string(),
                    ok: false,
                    status: "missing_key".to_string(),
                    message: "OpenAI API key is not configured.".to_string(),
                    latency_ms: elapsed_ms(started),
                });
            }
            let cfg = AiHttpConfig {
                connect_timeout: Duration::from_secs(5),
                total_timeout: Duration::from_secs(CLOUD_PROBE_TIMEOUT_SECS),
                max_retries: 0,
                max_response_bytes: PROBE_MAX_RESPONSE_BYTES,
            };
            let adapter = OpenAiAdapter::new(secret_store, model.clone(), cfg)?;
            let req = build_tiny_probe_request("openai", model);
            match adapter.complete_structured(req, &NeverCancelled).await {
                Ok(resp) => Ok(AiProbeResult {
                    provider: "openai".to_string(),
                    ok: true,
                    status: "connected".to_string(),
                    message: format!("Connected to OpenAI ({}).", resp.model_id),
                    latency_ms: elapsed_ms(started),
                }),
                Err(err) => Ok(classify_probe_error("openai", &err, started)),
            }
        }
        "gemini" => {
            let has_key = secret_store
                .get_secret(&SecretKey::gemini_api_key())?
                .is_some();
            if !has_key {
                return Ok(AiProbeResult {
                    provider: "gemini".to_string(),
                    ok: false,
                    status: "missing_key".to_string(),
                    message: "Gemini API key is not configured.".to_string(),
                    latency_ms: elapsed_ms(started),
                });
            }
            let cfg = AiHttpConfig {
                connect_timeout: Duration::from_secs(5),
                total_timeout: Duration::from_secs(CLOUD_PROBE_TIMEOUT_SECS),
                max_retries: 0,
                max_response_bytes: PROBE_MAX_RESPONSE_BYTES,
            };
            let adapter = GeminiAdapter::new(secret_store, model.clone(), cfg)?;
            let req = build_tiny_probe_request("gemini", model);
            match adapter.complete_structured(req, &NeverCancelled).await {
                Ok(resp) => Ok(AiProbeResult {
                    provider: "gemini".to_string(),
                    ok: true,
                    status: "connected".to_string(),
                    message: format!("Connected to Gemini ({}).", resp.model_id),
                    latency_ms: elapsed_ms(started),
                }),
                Err(err) => Ok(classify_probe_error("gemini", &err, started)),
            }
        }
        "openai_compatible" => {
            let candidate_url = match openai_compatible_base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw) => normalize_openai_compatible_endpoint(raw),
                None => DEFAULT_OPENAI_COMPATIBLE_ENDPOINT.to_string(),
            };
            let policy = OutboundNetPolicy::for_openai_compatible();
            if let Err(err) = policy.validate_url(&candidate_url) {
                return Ok(AiProbeResult {
                    provider: "openai_compatible".to_string(),
                    ok: false,
                    status: "invalid_url".to_string(),
                    message: redact_message(&err.to_string()),
                    latency_ms: elapsed_ms(started),
                });
            }

            let has_key = secret_store
                .get_secret(&SecretKey::openai_compatible_api_key())?
                .is_some();
            if !has_key {
                return Ok(AiProbeResult {
                    provider: "openai_compatible".to_string(),
                    ok: false,
                    status: "missing_key".to_string(),
                    message: "OpenAI-compatible API key is not configured.".to_string(),
                    latency_ms: elapsed_ms(started),
                });
            }
            let cfg = AiHttpConfig {
                connect_timeout: Duration::from_secs(5),
                total_timeout: Duration::from_secs(CLOUD_PROBE_TIMEOUT_SECS),
                max_retries: 0,
                max_response_bytes: PROBE_MAX_RESPONSE_BYTES,
            };
            let adapter = match OpenAiCompatibleAdapter::new(
                secret_store,
                Some(candidate_url),
                model.clone(),
                cfg,
            ) {
                Ok(a) => a,
                Err(err) => return Ok(classify_probe_error("openai_compatible", &err, started)),
            };
            let req = build_tiny_probe_request("openai_compatible", model);
            match adapter.complete_structured(req, &NeverCancelled).await {
                Ok(resp) => Ok(AiProbeResult {
                    provider: "openai_compatible".to_string(),
                    ok: true,
                    status: "connected".to_string(),
                    message: format!("Connected to OpenAI-compatible endpoint ({}).", resp.model_id),
                    latency_ms: elapsed_ms(started),
                }),
                Err(err) => Ok(classify_probe_error("openai_compatible", &err, started)),
            }
        }
        "anthropic_compatible" => {
            let candidate_url = match openai_compatible_base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw) => normalize_anthropic_endpoint(raw),
                None => DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT.to_string(),
            };
            let policy = OutboundNetPolicy::for_openai_compatible();
            if let Err(err) = policy.validate_url(&candidate_url) {
                return Ok(AiProbeResult {
                    provider: "anthropic_compatible".to_string(),
                    ok: false,
                    status: "invalid_url".to_string(),
                    message: redact_message(&err.to_string()),
                    latency_ms: elapsed_ms(started),
                });
            }

            let has_key = secret_store
                .get_secret(&SecretKey::anthropic_compatible_api_key())?
                .is_some();
            if !has_key {
                return Ok(AiProbeResult {
                    provider: "anthropic_compatible".to_string(),
                    ok: false,
                    status: "missing_key".to_string(),
                    message: "Anthropic-compatible API key is not configured.".to_string(),
                    latency_ms: elapsed_ms(started),
                });
            }
            let cfg = AiHttpConfig {
                connect_timeout: Duration::from_secs(5),
                total_timeout: Duration::from_secs(CLOUD_PROBE_TIMEOUT_SECS),
                max_retries: 0,
                max_response_bytes: PROBE_MAX_RESPONSE_BYTES,
            };
            let adapter = match AnthropicCompatibleAdapter::new(
                secret_store,
                Some(candidate_url),
                model.clone(),
                cfg,
            ) {
                Ok(a) => a,
                Err(err) => {
                    return Ok(classify_probe_error("anthropic_compatible", &err, started))
                }
            };
            let req = build_tiny_probe_request("anthropic_compatible", model);
            match adapter.complete_structured(req, &NeverCancelled).await {
                Ok(resp) => Ok(AiProbeResult {
                    provider: "anthropic_compatible".to_string(),
                    ok: true,
                    status: "connected".to_string(),
                    message: format!(
                        "Connected to Anthropic-compatible endpoint ({}).",
                        resp.model_id
                    ),
                    latency_ms: elapsed_ms(started),
                }),
                Err(err) => Ok(classify_probe_error("anthropic_compatible", &err, started)),
            }
        }
        "bedrock" => {
            let has_key = secret_store
                .get_secret(&SecretKey::bedrock_api_key())?
                .is_some();
            if !has_key {
                return Ok(AiProbeResult {
                    provider: "bedrock".to_string(),
                    ok: false,
                    status: "missing_key".to_string(),
                    message: "AWS Bedrock API key/credentials are not configured.".to_string(),
                    latency_ms: elapsed_ms(started),
                });
            }
            #[cfg(feature = "bedrock")]
            {
                let region = aws_region
                    .or_else(|| std::env::var("AWS_REGION").ok())
                    .unwrap_or_else(|| "us-east-1".to_string());
                let adapter =
                    crate::ai::BedrockAdapter::new(region, model.clone(), secret_store);
                let req = build_tiny_probe_request("bedrock", model);
                match adapter.complete_structured(req, &NeverCancelled).await {
                    Ok(resp) => Ok(AiProbeResult {
                        provider: "bedrock".to_string(),
                        ok: true,
                        status: "connected".to_string(),
                        message: format!("Connected to AWS Bedrock ({}).", resp.model_id),
                        latency_ms: elapsed_ms(started),
                    }),
                    Err(err) => Ok(classify_probe_error("bedrock", &err, started)),
                }
            }
            #[cfg(not(feature = "bedrock"))]
            {
                let _ = aws_region;
                Ok(AiProbeResult {
                    provider: "bedrock".to_string(),
                    ok: false,
                    status: "unreachable".to_string(),
                    message: "AWS Bedrock adapter feature is disabled in this build.".to_string(),
                    latency_ms: elapsed_ms(started),
                })
            }
        }
        other => Err(PortError::not_supported(format!(
            "unsupported AI provider '{other}'; expected mock | ollama | openai | gemini | bedrock | openai_compatible | anthropic_compatible"
        ))),
    }
}
