//! Google Gemini `generateContent` structured JSON adapter (`AGENTS.md` §4 & §7.3).
//!
//! Passes the API key strictly via `x-goog-api-key` header (never in URL query params).

use std::sync::Arc;

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities,
    AiProviderPort, AiRetryObserver, BoxFuture, CancellationCheck, NetworkState, PortError,
    PortErrorCategory, ReasoningEffort, SecretKey, SecretStore, TokenUsage,
};
use p2a_security::OutboundNetPolicy;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use serde_json::Value;

use crate::ai::http_transport::{
    build_http_client, get_secret_nonblocking, post_json_bounded_with_observer, AiHttpConfig,
    BoundedJsonPost,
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
    secret_store: Arc<dyn SecretStore>,
    policy: OutboundNetPolicy,
    http_cfg: AiHttpConfig,
    client: reqwest::Client,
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
        secret_store: Arc<dyn SecretStore>,
        default_model: Option<String>,
        http_cfg: AiHttpConfig,
    ) -> Result<Self, PortError> {
        let model = default_model.unwrap_or_else(|| DEFAULT_GEMINI_MODEL.to_string());
        validate_gemini_model_id(&model)?;
        let client = build_http_client(&http_cfg)?;
        Ok(Self {
            base_url: "https://generativelanguage.googleapis.com/v1beta/models".to_string(),
            default_model: model,
            secret_store,
            policy: OutboundNetPolicy::cloud_ai_default(),
            http_cfg,
            client,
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

/// Returns `true` when `model` belongs to the `gemini-2.5-*` family supporting `thinkingConfig`.
pub fn model_supports_gemini_thinking(model: &str) -> bool {
    let bare = model
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .to_ascii_lowercase();
    bare.starts_with("gemini-2.5")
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
            gen_cfg["thinkingConfig"] = serde_json::json!({
                "thinkingBudget": budget
            });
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
    let content = val
        .get("candidates")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|cand| cand.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(|p| p.as_array())
        .and_then(|parts| parts.first())
        .and_then(|part| part.get("text"))
        .and_then(|s| s.as_str())
        .ok_or_else(|| {
            PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                "Gemini response missing candidates[0].content.parts[0].text",
                false,
            )
        })?
        .to_string();

    let usage_meta = val.get("usageMetadata");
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
            supports_vision: true,
            supports_tool_calls: true,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 8192,
            network_state: NetworkState::OnlineRequired,
            data_residency: "google-cloud".to_string(),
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
        Box::pin(async move {
            let model =
                validate_gemini_model_id(request.model.as_deref().unwrap_or(&self.default_model))?;
            let url = format!(
                "{}/{model}:generateContent",
                self.base_url.trim_end_matches('/')
            );
            self.policy
                .validate_url(&url)
                .map_err(|err| PortError::policy_denied(err.to_string()))?;

            let api_key = get_secret_nonblocking(&self.secret_store, SecretKey::gemini_api_key())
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
            let raw = post_json_bounded_with_observer(
                BoundedJsonPost {
                    provider_id: "gemini",
                    client: &self.client,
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

            parse_gemini_response_body(&raw, &request.request_id, model)
        })
    }
}
