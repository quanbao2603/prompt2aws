//! Local-first Ollama adapter (`http://127.0.0.1:11434/api/chat`, `NetworkState::LocalOnly`).

use std::sync::Arc;

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiDeltaSink,
    AiProviderCapabilities, AiProviderPort, AiRetryObserver, BoxFuture, CancellationCheck,
    NetworkState, PortError, PortErrorCategory, ReasoningEffort, TokenUsage,
};
use p2a_security::OutboundNetPolicy;
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE};
use serde_json::Value;

use crate::ai::http_transport::{
    build_http_client, post_json_bounded_with_observer, post_json_streaming_lines, AiHttpConfig,
    BoundedJsonPost,
};
use crate::ai::streaming_parsers::OllamaStreamAccumulator;

pub const DEFAULT_OLLAMA_ENDPOINT: &str = "http://127.0.0.1:11434/api/chat";
pub const DEFAULT_OLLAMA_MODEL: &str = "llama3.1:8b";
pub const DEFAULT_OLLAMA_NUM_CTX: u32 = 32_768;

fn model_supports_ollama_thinking(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower.contains("qwen3")
        || lower.contains("deepseek-r1")
        || lower.contains("deepseek-reasoner")
        || lower.contains("qwq")
}

pub struct OllamaAdapter {
    endpoint: String,
    default_model: String,
    policy: OutboundNetPolicy,
    http_cfg: AiHttpConfig,
    client: reqwest::Client,
}

impl std::fmt::Debug for OllamaAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OllamaAdapter")
            .field("endpoint", &self.endpoint)
            .field("default_model", &self.default_model)
            .finish()
    }
}

impl OllamaAdapter {
    pub fn new(
        endpoint: Option<String>,
        default_model: Option<String>,
        http_cfg: AiHttpConfig,
    ) -> Result<Self, PortError> {
        let client = build_http_client(&http_cfg)?;
        Ok(Self {
            endpoint: endpoint.unwrap_or_else(|| DEFAULT_OLLAMA_ENDPOINT.to_string()),
            default_model: default_model.unwrap_or_else(|| DEFAULT_OLLAMA_MODEL.to_string()),
            policy: OutboundNetPolicy::for_local_ollama(),
            http_cfg,
            client,
        })
    }

    /// Overrides the outbound SSRF policy (e.g., `OutboundNetPolicy::for_loopback_test(port)` in tests).
    pub fn with_policy(mut self, policy: OutboundNetPolicy) -> Self {
        self.policy = policy;
        self
    }
}

/// Pure wire request builder (unit-testable offline).
pub fn build_ollama_request_body(request: &AiCompletionRequest, default_model: &str) -> Value {
    let model = request.model.as_deref().unwrap_or(default_model);
    let num_ctx = DEFAULT_OLLAMA_NUM_CTX
        .max(request.max_output_tokens.saturating_mul(2))
        .min(131_072);
    let mut user_msg = serde_json::json!({
        "role": "user",
        "content": request.user_prompt
    });
    if !request.image_attachments.is_empty() {
        let images: Vec<&str> = request
            .image_attachments
            .iter()
            .map(|img| img.base64_data.as_str())
            .collect();
        user_msg["images"] = serde_json::json!(images);
    }

    let mut body = serde_json::json!({
        "model": model,
        "stream": false,
        "options": {
            "temperature": f64::from(request.temperature_tenths) / 10.0,
            "num_predict": request.max_output_tokens,
            "num_ctx": num_ctx
        },
        "messages": [
            { "role": "system", "content": request.system_prompt },
            user_msg
        ]
    });
    match request.reasoning_effort {
        Some(ReasoningEffort::None) => {
            body["think"] = Value::Bool(false);
        }
        Some(ReasoningEffort::Low | ReasoningEffort::Medium | ReasoningEffort::High)
            if model_supports_ollama_thinking(model) =>
        {
            body["think"] = Value::Bool(true);
        }
        None | Some(ReasoningEffort::Auto) if model_supports_ollama_thinking(model) => {
            body["think"] = Value::Bool(false);
        }
        _ => {}
    }
    if request.expect_json {
        body["format"] = Value::String("json".to_string());
    }
    body
}

/// Pure wire response parser (unit-testable offline).
pub fn parse_ollama_response_body(
    raw_json: &str,
    request_id: &str,
    fallback_model: &str,
) -> Result<AiCompletionResponse, PortError> {
    let val: Value = serde_json::from_str(raw_json).map_err(|err| {
        PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("Ollama returned malformed JSON: {err}"),
            false,
        )
    })?;
    let content = val
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(|s| s.as_str())
        .ok_or_else(|| {
            PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                "Ollama response missing message.content",
                false,
            )
        })?
        .to_string();
    let model_id = val
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or(fallback_model)
        .to_string();
    let input_tokens = val
        .get("prompt_eval_count")
        .and_then(|v| v.as_u64())
        .and_then(|n| u32::try_from(n).ok());
    let output_tokens = val
        .get("eval_count")
        .and_then(|v| v.as_u64())
        .and_then(|n| u32::try_from(n).ok());
    let total_tokens = match (input_tokens, output_tokens) {
        (Some(a), Some(b)) => Some(a.saturating_add(b)),
        _ => None,
    };

    Ok(AiCompletionResponse {
        provider_id: "ollama".to_string(),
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

impl AiProviderPort for OllamaAdapter {
    fn provider_id(&self) -> &str {
        "ollama"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "ollama".to_string(),
            model_id: self.default_model.clone(),
            supports_structured_json: true,
            supports_vision: true,
            supports_tool_calls: false,
            max_context_bytes: 128 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-loopback".to_string(),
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
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            let mut body = build_ollama_request_body(&request, &self.default_model);
            let Some(sink) = delta_sink else {
                let raw = post_json_bounded_with_observer(
                    BoundedJsonPost {
                        provider_id: "ollama",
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
                return parse_ollama_response_body(&raw, &request.request_id, &self.default_model);
            };

            body["stream"] = Value::Bool(true);
            let mut acc = OllamaStreamAccumulator::new(&request.request_id, &self.default_model);
            post_json_streaming_lines(
                BoundedJsonPost {
                    provider_id: "ollama",
                    client: &self.client,
                    policy: &self.policy,
                    cfg: &self.http_cfg,
                    url: &self.endpoint,
                    headers,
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
