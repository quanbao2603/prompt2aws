//! SSRF-hardened Anthropic Messages API compatible adapter (Anthropic, Claude proxies,
//! or custom HTTPS / localhost gateways) (`AGENTS.md` §4, §7.3, §15).

use std::sync::Arc;

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiDeltaSink,
    AiProviderCapabilities, AiProviderPort, AiRetryObserver, BoxFuture, CancellationCheck,
    NetworkState, PortError, PortErrorCategory, ReasoningEffort, SecretKey, SecretStore,
    TokenUsage,
};
use p2a_security::OutboundNetPolicy;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use serde_json::Value;

use crate::ai::http_transport::{
    build_http_client, get_secret_nonblocking, post_json_bounded_with_observer,
    post_json_streaming_lines, with_sse_accept_header, AiHttpConfig, BoundedJsonPost,
};
use crate::ai::streaming_parsers::AnthropicStreamAccumulator;

pub const DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT: &str = "https://api.anthropic.com/v1/messages";
pub const DEFAULT_ANTHROPIC_COMPATIBLE_MODEL: &str = "claude-3-7-sonnet-20250219";
pub const ANTHROPIC_API_VERSION: &str = "2023-06-01";
const ANTHROPIC_CACHE_THRESHOLD_BYTES: usize = 256;

fn model_supports_anthropic_thinking(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower.contains("claude-3-7")
        || lower.contains("claude-3.7")
        || lower.contains("claude-sonnet-4")
        || lower.contains("claude-opus-4")
        || lower.contains("claude-haiku-4")
        || lower.contains("claude-4")
}

/// Normalizes a user-supplied base URL into an Anthropic Messages endpoint:
/// - Empty -> `DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT`
/// - Ends with `/messages` -> used as-is
/// - Ends with `/v1` -> appends `/messages`
/// - Otherwise -> appends `/v1/messages`
pub fn normalize_anthropic_endpoint(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT.to_string();
    }
    if trimmed.ends_with("/messages") {
        return trimmed.to_string();
    }
    if trimmed.ends_with("/v1") {
        return format!("{trimmed}/messages");
    }
    format!("{trimmed}/v1/messages")
}

/// Pure wire request builder for Anthropic Messages API (unit-testable offline).
/// Emits Anthropic multimodal `content` array (images followed by text) when `image_attachments`
/// is non-empty; otherwise sends plain text `content`.
pub fn build_anthropic_request_body(request: &AiCompletionRequest, default_model: &str) -> Value {
    let model = request
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or(default_model);

    let user_content = if request.image_attachments.is_empty() {
        Value::String(request.user_prompt.clone())
    } else {
        let mut parts = Vec::with_capacity(request.image_attachments.len() + 1);
        for img in &request.image_attachments {
            parts.push(serde_json::json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": img.mime_type,
                    "data": img.base64_data
                }
            }));
        }
        parts.push(serde_json::json!({
            "type": "text",
            "text": request.user_prompt
        }));
        Value::Array(parts)
    };

    let max_tokens = request.max_output_tokens.max(1);
    let system_value = if request.system_prompt.len() >= ANTHROPIC_CACHE_THRESHOLD_BYTES {
        serde_json::json!([{
            "type": "text",
            "text": request.system_prompt,
            "cache_control": { "type": "ephemeral" }
        }])
    } else {
        Value::String(request.system_prompt.clone())
    };

    let mut body = serde_json::json!({
        "model": model,
        "max_tokens": max_tokens,
        "system": system_value,
        "messages": [
            {
                "role": "user",
                "content": user_content
            }
        ]
    });

    let thinking_budget = if model_supports_anthropic_thinking(model) {
        match request.reasoning_effort {
            Some(ReasoningEffort::Low) => Some(2_048u32),
            Some(ReasoningEffort::Medium) => Some(4_096u32),
            Some(ReasoningEffort::High) => Some(8_192u32),
            _ => None,
        }
    } else {
        None
    };

    if let Some(desired_budget) = thinking_budget.filter(|_| max_tokens > 1_024) {
        let clamped_budget = desired_budget.min(max_tokens.saturating_sub(1)).max(1_024);
        body["thinking"] = serde_json::json!({
            "type": "enabled",
            "budget_tokens": clamped_budget
        });
    } else {
        body["temperature"] = serde_json::json!(f64::from(request.temperature_tenths) / 10.0);
        if model_supports_anthropic_thinking(model)
            && request.reasoning_effort == Some(ReasoningEffort::None)
        {
            body["thinking"] = serde_json::json!({ "type": "disabled" });
        }
    }
    body
}

/// Pure wire response parser for Anthropic Messages API (unit-testable offline).
/// Joins all `content` blocks with `type == "text"` and extracts `usage.input_tokens`
/// / `usage.output_tokens`.
pub fn parse_anthropic_response_body(
    raw_json: &str,
    request_id: &str,
    fallback_model: &str,
) -> Result<AiCompletionResponse, PortError> {
    let val: Value = serde_json::from_str(raw_json).map_err(|err| {
        PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("anthropic_compatible returned malformed JSON: {err}"),
            false,
        )
    })?;

    let stop_reason = val
        .get("stop_reason")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if stop_reason == Some("refusal") {
        return Err(PortError::new(
            port_error_codes::POLICY_DENIED,
            PortErrorCategory::PolicyDenied,
            "anthropic_compatible refused completion (stop_reason=refusal)",
            false,
        ));
    }

    let blocks = val
        .get("content")
        .and_then(|c| c.as_array())
        .ok_or_else(|| {
            PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                "anthropic_compatible response missing content array",
                false,
            )
        })?;

    let mut text_parts: Vec<&str> = Vec::new();
    for block in blocks {
        if block.get("type").and_then(|t| t.as_str()) == Some("text") {
            if let Some(txt) = block.get("text").and_then(|t| t.as_str()) {
                text_parts.push(txt);
            }
        }
    }

    if text_parts.is_empty() {
        let reason_note = stop_reason
            .map(|r| format!(" (stop_reason={r})"))
            .unwrap_or_default();
        return Err(PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("anthropic_compatible response missing text content blocks{reason_note}"),
            false,
        ));
    }

    let content = text_parts.join("");
    let model_id = val
        .get("model")
        .and_then(|m| m.as_str())
        .filter(|m| !m.trim().is_empty())
        .unwrap_or(fallback_model)
        .to_string();

    let usage_val = val.get("usage");
    let input_tokens = usage_val
        .and_then(|u| u.get("input_tokens"))
        .and_then(|v| v.as_u64())
        .and_then(|n| u32::try_from(n).ok());
    let output_tokens = usage_val
        .and_then(|u| u.get("output_tokens"))
        .and_then(|v| v.as_u64())
        .and_then(|n| u32::try_from(n).ok());
    let total_tokens = match (input_tokens, output_tokens) {
        (Some(inp), Some(out)) => Some(inp.saturating_add(out)),
        _ => None,
    };

    Ok(AiCompletionResponse {
        provider_id: "anthropic_compatible".to_string(),
        model_id,
        request_id: request_id.to_string(),
        content,
        usage: TokenUsage {
            input_tokens,
            output_tokens,
            total_tokens,
        },
    })
}

pub struct AnthropicCompatibleAdapter {
    endpoint: String,
    default_model: String,
    secret_store: Arc<dyn SecretStore>,
    policy: OutboundNetPolicy,
    http_cfg: AiHttpConfig,
    client: reqwest::Client,
}

impl std::fmt::Debug for AnthropicCompatibleAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnthropicCompatibleAdapter")
            .field("endpoint", &self.endpoint)
            .field("default_model", &self.default_model)
            .finish()
    }
}

impl AnthropicCompatibleAdapter {
    pub fn new(
        secret_store: Arc<dyn SecretStore>,
        base_url: Option<String>,
        default_model: Option<String>,
        http_cfg: AiHttpConfig,
    ) -> Result<Self, PortError> {
        Self::new_with_policy(
            secret_store,
            base_url,
            default_model,
            http_cfg,
            OutboundNetPolicy::for_openai_compatible(),
        )
    }

    /// Constructs the adapter using an explicit SSRF `OutboundNetPolicy`
    /// (e.g., `OutboundNetPolicy::for_loopback_test(port)` for offline loopback contract tests).
    pub fn new_with_policy(
        secret_store: Arc<dyn SecretStore>,
        base_url: Option<String>,
        default_model: Option<String>,
        http_cfg: AiHttpConfig,
        policy: OutboundNetPolicy,
    ) -> Result<Self, PortError> {
        let endpoint = match base_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => normalize_anthropic_endpoint(raw),
            None => DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT.to_string(),
        };
        policy.validate_url(&endpoint).map_err(|err| {
            PortError::new(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                err.to_string(),
                false,
            )
        })?;
        let client = build_http_client(&http_cfg)?;
        Ok(Self {
            endpoint,
            default_model: default_model
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_ANTHROPIC_COMPATIBLE_MODEL.to_string()),
            secret_store,
            policy,
            http_cfg,
            client,
        })
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }
}

impl AiProviderPort for AnthropicCompatibleAdapter {
    fn provider_id(&self) -> &str {
        "anthropic_compatible"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        let is_local = self
            .policy
            .validate_url(&self.endpoint)
            .map(|v| v.is_local_loopback)
            .unwrap_or(false);
        AiProviderCapabilities {
            provider_id: "anthropic_compatible".to_string(),
            model_id: self.default_model.clone(),
            supports_structured_json: true,
            supports_vision: true,
            supports_tool_calls: true,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 16_384,
            network_state: if is_local {
                NetworkState::LocalOnly
            } else {
                NetworkState::OnlineRequired
            },
            data_residency: if is_local {
                "local-loopback".to_string()
            } else {
                "custom-anthropic-compatible".to_string()
            },
        }
    }

    fn complete_structured<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        self.complete_structured_with_observer(request, cancel, None)
    }

    fn complete_structured_with_observer<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        self.complete_structured_streaming(request, cancel, observer, None)
    }

    fn complete_structured_streaming<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
        delta_sink: Option<Arc<dyn AiDeltaSink>>,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            let api_key = get_secret_nonblocking(
                &self.secret_store,
                SecretKey::anthropic_compatible_api_key(),
            )
            .await?
            .ok_or_else(|| {
                PortError::not_configured(
                    "Anthropic-compatible API key missing; configure P2A_ANTHROPIC_COMPATIBLE_API_KEY or session model profile",
                )
            })?;

            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            let key_val = HeaderValue::from_str(api_key.expose_secret()).map_err(|_| {
                PortError::new(
                    port_error_codes::AUTH_FAILED,
                    PortErrorCategory::Auth,
                    "Anthropic-compatible API key contains invalid header characters",
                    false,
                )
            })?;
            headers.insert(HeaderName::from_static("x-api-key"), key_val);
            headers.insert(
                HeaderName::from_static("anthropic-version"),
                HeaderValue::from_static(ANTHROPIC_API_VERSION),
            );

            let mut body = build_anthropic_request_body(&request, &self.default_model);
            let Some(sink) = delta_sink else {
                let raw = post_json_bounded_with_observer(
                    BoundedJsonPost {
                        provider_id: "anthropic_compatible",
                        client: &self.client,
                        policy: &self.policy,
                        cfg: &self.http_cfg,
                        url: &self.endpoint,
                        headers,
                        body: &body,
                    },
                    cancel,
                    observer.as_deref(),
                )
                .await?;
                return parse_anthropic_response_body(
                    &raw,
                    &request.request_id,
                    &self.default_model,
                );
            };

            body["stream"] = Value::Bool(true);
            let mut acc = AnthropicStreamAccumulator::new(&request.request_id, &self.default_model);
            post_json_streaming_lines(
                BoundedJsonPost {
                    provider_id: "anthropic_compatible",
                    client: &self.client,
                    policy: &self.policy,
                    cfg: &self.http_cfg,
                    url: &self.endpoint,
                    headers: with_sse_accept_header(headers),
                    body: &body,
                },
                cancel,
                observer.as_deref(),
                |line| acc.push_line(line, Some(sink.as_ref())),
            )
            .await?;
            acc.finish()
        })
    }
}
