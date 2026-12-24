//! Google Gemini `generateContent` structured JSON adapter (`AGENTS.md` §4 & §7.3).
//!
//! Passes the API key strictly via `x-goog-api-key` header (never in URL query params).

use std::sync::Arc;

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiExecutionHooks,
    AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck, NetworkState, PortError,
    PortErrorCategory, ReasoningEffort, SecretKey, SecretReader, TokenUsage,
};
use p2a_security::OutboundNetPolicy;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use serde_json::Value;

use crate::ai::capabilities::{model_supports_gemini_vision, normalize_request_images};
use crate::ai::streaming_parsers_ext::GeminiStreamAccumulator;
use crate::shared::http_transport::{
    get_secret_nonblocking, post_json_bounded_with_observer, post_json_streaming_lines,
    with_sse_accept_header, AiHttpConfig, BoundedJsonPost,
};

pub const DEFAULT_GEMINI_MODEL: &str = "gemini-2.5-flash";
pub const GEMINI_INVALID_MODEL_ERROR_CODE: &str = "AI_GEMINI_INVALID_MODEL";

/// Strictly validates a Gemini model identifier against `[A-Za-z0-9._-]+` and rejects
/// path traversal segments (`..`), query/fragment delimiters (`?`, `#`), slashes (`/`),
/// and whitespace before URL interpolation (`P2-2`).
pub fn validate_gemini_model_id(model: &str) -> Result<&str, PortError> {
    let valid_chars = !model.is_empty()
        && model != "."
        && model != ".."
        && !model.contains("..")
        && model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid_chars {
        return Err(PortError::new(
            GEMINI_INVALID_MODEL_ERROR_CODE,
            PortErrorCategory::PolicyDenied,
            "InvalidInput: Gemini model identifier must strictly match [A-Za-z0-9._-]+ without path traversal",
            false,
        ));
    }
    Ok(model)
}

pub struct GeminiAdapter {
    base_url: String,
    default_model: String,
    secret_store: Arc<dyn SecretReader>,
    policy: OutboundNetPolicy,
    http_cfg: AiHttpConfig,
}

impl std::fmt::Debug for GeminiAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeminiAdapter")
            .field("base_url", &self.base_url)
            .field("default_model", &self.default_model)
            .finish()
    }
}

impl GeminiAdapter {
    pub fn new(
        secret_store: Arc<dyn SecretReader>,
        default_model: Option<String>,
        http_cfg: AiHttpConfig,
    ) -> Result<Self, PortError> {
        Self::new_with_policy(
            secret_store,
            None,
            default_model,
            http_cfg,
            OutboundNetPolicy::cloud_ai_default(),
        )
    }

    /// Constructs the Gemini adapter with fail-fast base URL and model validation against `policy`.
    pub fn new_with_policy(
        secret_store: Arc<dyn SecretReader>,
        base_url: Option<String>,
        default_model: Option<String>,
        http_cfg: AiHttpConfig,
        policy: OutboundNetPolicy,
    ) -> Result<Self, PortError> {
        let model = default_model.unwrap_or_else(|| DEFAULT_GEMINI_MODEL.to_string());
        validate_gemini_model_id(&model)?;
        let resolved_base = base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                "https://generativelanguage.googleapis.com/v1beta/models".to_string()
            });
        let probe_url = format!(
            "{}/{model}:generateContent",
            resolved_base.trim_end_matches('/')
        );
        policy
            .validate_url(&probe_url)
            .map_err(|err| PortError::policy_denied(err.to_string()))?;
        Ok(Self {
            base_url: resolved_base,
            default_model: model,
            secret_store,
            policy,
            http_cfg,
        })
    }

    pub fn with_base_url_and_policy(
        mut self,
        base_url: impl Into<String>,
        policy: OutboundNetPolicy,
    ) -> Self {
        self.base_url = base_url.into();
        self.policy = policy;
        self
    }

    pub fn with_policy(mut self, policy: OutboundNetPolicy) -> Self {
        self.policy = policy;
        self
    }
}

fn bare_gemini_model(model: &str) -> String {
    model
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .to_ascii_lowercase()
}

/// Returns `true` when `model` belongs to the `gemini-2.5-*` or `gemini-3-*` family supporting `thinkingConfig`.
pub fn model_supports_gemini_thinking(model: &str) -> bool {
    let bare = bare_gemini_model(model);
    bare.starts_with("gemini-2.5") || bare.starts_with("gemini-3")
}

fn model_forbids_zero_thinking_budget(model: &str) -> bool {
    bare_gemini_model(model).starts_with("gemini-2.5-pro")
}

fn gemini_thinking_budget(effort: ReasoningEffort, max_output_tokens: u32) -> u32 {
    let raw = match effort {
        ReasoningEffort::Auto | ReasoningEffort::None => 0,
        ReasoningEffort::Low => 1024,
        ReasoningEffort::Medium => 4096,
        ReasoningEffort::High => 8192,
    };
    if raw == 0 {
        return 0;
    }
    if max_output_tokens > 0 {
        raw.min(max_output_tokens.saturating_sub(512))
    } else {
        raw
    }
}

/// Pure wire request builder (unit-testable offline, defaulting model to `DEFAULT_GEMINI_MODEL`).
/// Appends Gemini `inlineData` parts when `image_attachments` is non-empty.
pub fn build_gemini_request_body(request: &AiCompletionRequest) -> Value {
    build_gemini_request_body_for_model(request, DEFAULT_GEMINI_MODEL)
}

/// Model-aware Gemini wire request builder mapping `max_output_tokens` and `gemini-2.5-*`
/// `thinkingConfig.thinkingBudget` safely (`Wave U8 / P1-4`).
pub fn build_gemini_request_body_for_model(
    request: &AiCompletionRequest,
    default_model: &str,
) -> Value {
    let mut gen_cfg = serde_json::json!({
        "temperature": f64::from(request.temperature_tenths) / 10.0,
    });
    if request.max_output_tokens > 0 {
        gen_cfg["maxOutputTokens"] = serde_json::json!(request.max_output_tokens);
    }
    if request.expect_json {
        gen_cfg["responseMimeType"] = Value::String("application/json".to_string());
    }
    let model = request.model.as_deref().unwrap_or(default_model);
    if model_supports_gemini_thinking(model) {
        if let Some(effort) = request
            .reasoning_effort
            .filter(|e| *e != ReasoningEffort::Auto)
        {
            let budget = gemini_thinking_budget(effort, request.max_output_tokens);
            if model_forbids_zero_thinking_budget(model) {
                if effort != ReasoningEffort::None {
                    if budget >= 128 {
                        gen_cfg["thinkingConfig"] = serde_json::json!({
                            "thinkingBudget": budget
                        });
                    } else if request.max_output_tokens == 0 || request.max_output_tokens > 256 {
                        gen_cfg["thinkingConfig"] = serde_json::json!({
                            "thinkingBudget": 128
                        });
                    }
                }
            } else {
                gen_cfg["thinkingConfig"] = serde_json::json!({
                    "thinkingBudget": budget
                });
            }
        }
    }
    let mut parts = Vec::with_capacity(1 + request.image_attachments.len());
    parts.push(serde_json::json!({ "text": request.user_prompt }));
    for img in &request.image_attachments {
        parts.push(serde_json::json!({
            "inlineData": {
                "mimeType": img.mime_type,
                "data": img.base64_data
            }
        }));
    }
    serde_json::json!({
        "systemInstruction": {
            "parts": [{ "text": request.system_prompt }]
        },
        "contents": [
            {
                "role": "user",
                "parts": parts
            }
        ],
        "generationConfig": gen_cfg
    })
}

/// Pure wire response parser (unit-testable offline).
pub fn parse_gemini_response_body(
    raw_json: &str,
    request_id: &str,
    model_id: &str,
) -> Result<AiCompletionResponse, PortError> {
    let val: Value = serde_json::from_str(raw_json).map_err(|err| {
        PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("Gemini returned malformed JSON: {err}"),
            false,
        )
    })?;
    let first_cand = val
        .get("candidates")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first());
    let finish_reason = first_cand
        .and_then(|c| c.get("finishReason"))
        .and_then(Value::as_str);
    let usage_meta = val.get("usageMetadata");
    let thoughts_tokens = usage_meta
        .and_then(|u| u.get("thoughtsTokenCount"))
        .and_then(Value::as_u64);
    let parts = first_cand
        .and_then(|cand| cand.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(|p| p.as_array());

    let mut content = String::new();
    let mut saw_thought = false;
    if let Some(parts_arr) = parts {
        for part in parts_arr {
            if part.get("thought").and_then(Value::as_bool) == Some(true) {
                saw_thought = true;
                continue;
            }
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                content.push_str(text);
            }
        }
    }
    if content.trim().is_empty() {
        let fr = finish_reason.unwrap_or("unknown");
        let thoughts_str = thoughts_tokens.map_or_else(|| "none".to_string(), |n| n.to_string());
        let msg = if parts.is_none() {
            format!("Gemini response missing candidates[0].content.parts (model={model_id}, finishReason={fr}, thoughtsTokenCount={thoughts_str})")
        } else if finish_reason == Some("MAX_TOKENS") || saw_thought {
            format!(
                "Gemini model '{model_id}' returned empty answer text (finishReason={fr}, thoughtsTokenCount={thoughts_str}); raise max_output_tokens or lower reasoning_effort"
            )
        } else {
            format!("Gemini response missing non-thought text part (model={model_id}, finishReason={fr}, thoughtsTokenCount={thoughts_str})")
        };
        return Err(PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            msg,
            false,
        ));
    }

    let usage = TokenUsage {
        input_tokens: usage_meta
            .and_then(|u| u.get("promptTokenCount"))
            .and_then(|v| v.as_u64())
            .and_then(|n| u32::try_from(n).ok()),
        output_tokens: usage_meta
            .and_then(|u| u.get("candidatesTokenCount"))
            .and_then(|v| v.as_u64())
            .and_then(|n| u32::try_from(n).ok()),
        total_tokens: usage_meta
            .and_then(|u| u.get("totalTokenCount"))
            .and_then(|v| v.as_u64())
            .and_then(|n| u32::try_from(n).ok()),
    };

    Ok(AiCompletionResponse {
        provider_id: "gemini".to_string(),
        model_id: model_id.to_string(),
        request_id: request_id.to_string(),
        content,
        usage,
    })
}

impl AiProviderPort for GeminiAdapter {
    fn provider_id(&self) -> &str {
        "gemini"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "gemini".to_string(),
            model_id: self.default_model.clone(),
            supports_structured_json: true,
            supports_vision: model_supports_gemini_vision(&self.default_model),
            supports_tool_calls: false,
            supports_streaming: true,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 8192,
            network_state: NetworkState::OnlineRequired,
            data_residency: "google-cloud".to_string(),
        }
    }

    fn complete<'a>(
        &'a self,
        mut request: AiCompletionRequest,
        hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        let observer = hooks.observer;
        let delta_sink = hooks.delta_sink;
        Box::pin(async move {
            normalize_request_images(&mut request)?;
            let model =
                validate_gemini_model_id(request.model.as_deref().unwrap_or(&self.default_model))?;
            let action = if delta_sink.is_some() {
                "streamGenerateContent?alt=sse"
            } else {
                "generateContent"
            };
            let url = format!("{}/{model}:{action}", self.base_url.trim_end_matches('/'));
            self.policy
                .validate_url(&url)
                .map_err(|err| PortError::policy_denied(err.to_string()))?;

            let api_key =
                get_secret_nonblocking(&self.secret_store, SecretKey::provider_api_key("gemini"))
                    .await?
                    .ok_or_else(|| {
                        PortError::not_configured(
                            "Gemini API key missing; configure P2A_GEMINI_API_KEY or OS keyring",
                        )
                    })?;

            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            let key_val = HeaderValue::from_str(api_key.expose_secret()).map_err(|_| {
                PortError::new(
                    port_error_codes::AUTH_FAILED,
                    PortErrorCategory::Auth,
                    "Gemini API key contains invalid header characters",
                    false,
                )
            })?;
            headers.insert(HeaderName::from_static("x-goog-api-key"), key_val);

            let body = build_gemini_request_body_for_model(&request, model);
            let Some(sink) = delta_sink else {
                let raw = post_json_bounded_with_observer(
                    BoundedJsonPost {
                        provider_id: "gemini",
                        policy: &self.policy,
                        cfg: &self.http_cfg,
                        url: &url,
                        headers,
                        body: &body,
                    },
                    cancel,
                    observer.as_deref(),
                )
                .await?;
                return parse_gemini_response_body(&raw, &request.request_id, model);
            };

            let mut acc = GeminiStreamAccumulator::new(&request.request_id, model);
            post_json_streaming_lines(
                BoundedJsonPost {
                    provider_id: "gemini",
                    policy: &self.policy,
                    cfg: &self.http_cfg,
                    url: &url,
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
