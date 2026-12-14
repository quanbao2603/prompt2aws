//! OpenAI Chat Completions structured JSON adapter & shared OpenAI wire client (`AGENTS.md` §4 & §7.3).

use std::sync::Arc;

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiDeltaSink,
    AiProviderCapabilities, AiProviderPort, AiRetryObserver, BoxFuture, CancellationCheck,
    NetworkState, PortError, PortErrorCategory, ReasoningEffort, SecretKey, SecretStore,
};
use p2a_security::OutboundNetPolicy;
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use serde_json::Value;

use crate::ai::http_transport::{
    build_http_client, get_secret_nonblocking, post_json_bounded_with_observer,
    post_json_streaming_lines, with_sse_accept_header, AiHttpConfig, BoundedJsonPost,
};
pub use crate::ai::openai_parse::{
    parse_openai_response_body, parse_openai_response_body_with_provider,
};
use crate::ai::streaming_parsers::OpenAiStreamAccumulator;

pub const DEFAULT_OPENAI_ENDPOINT: &str = "https://api.openai.com/v1/chat/completions";
pub const DEFAULT_OPENAI_MODEL: &str = "gpt-4.1-mini";

/// Shared OpenAI Chat Completions wire transport used by both `OpenAiAdapter` and
/// `OpenAiCompatibleAdapter` (`P2-2`).
pub(crate) struct OpenAiWireClient {
    pub(crate) provider_id: &'static str,
    pub(crate) endpoint: String,
    pub(crate) default_model: String,
    pub(crate) secret_store: Arc<dyn SecretStore>,
    pub(crate) secret_key: SecretKey,
    pub(crate) missing_key_message: &'static str,
    pub(crate) invalid_key_message: &'static str,
    pub(crate) policy: OutboundNetPolicy,
    pub(crate) http_cfg: AiHttpConfig,
    pub(crate) client: reqwest::Client,
}

impl std::fmt::Debug for OpenAiWireClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiWireClient")
            .field("provider_id", &self.provider_id)
            .field("endpoint", &self.endpoint)
            .field("default_model", &self.default_model)
            .finish()
    }
}

/// Configuration for constructing an [`OpenAiWireClient`].
pub(crate) struct OpenAiWireConfig {
    pub(crate) provider_id: &'static str,
    pub(crate) endpoint: String,
    pub(crate) default_model: String,
    pub(crate) secret_store: Arc<dyn SecretStore>,
    pub(crate) secret_key: SecretKey,
    pub(crate) missing_key_message: &'static str,
    pub(crate) invalid_key_message: &'static str,
    pub(crate) policy: OutboundNetPolicy,
    pub(crate) http_cfg: AiHttpConfig,
}

impl OpenAiWireClient {
    pub(crate) fn new(config: OpenAiWireConfig) -> Result<Self, PortError> {
        let client = build_http_client(&config.http_cfg)?;
        Ok(Self {
            provider_id: config.provider_id,
            endpoint: config.endpoint,
            default_model: config.default_model,
            secret_store: config.secret_store,
            secret_key: config.secret_key,
            missing_key_message: config.missing_key_message,
            invalid_key_message: config.invalid_key_message,
            policy: config.policy,
            http_cfg: config.http_cfg,
            client,
        })
    }

    pub(crate) async fn complete_structured_streaming(
        &self,
        request: AiCompletionRequest,
        cancel: &dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
        delta_sink: Option<Arc<dyn AiDeltaSink>>,
    ) -> Result<AiCompletionResponse, PortError> {
        let api_key = {
            self.policy
                .validate_url(&self.endpoint)
                .map_err(|err| PortError::policy_denied(err.to_string()))?;
            get_secret_nonblocking(&self.secret_store, self.secret_key.clone())
                .await?
                .ok_or_else(|| PortError::not_configured(self.missing_key_message))?
        };

        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let auth_val = HeaderValue::from_str(&format!("Bearer {}", api_key.expose_secret()))
            .map_err(|_| {
                PortError::new(
                    port_error_codes::AUTH_FAILED,
                    PortErrorCategory::Auth,
                    self.invalid_key_message,
                    false,
                )
            })?;
        headers.insert(AUTHORIZATION, auth_val);

        let mut body = build_openai_request_body(&request, &self.default_model);
        let Some(sink) = delta_sink else {
            let raw = post_json_bounded_with_observer(
                BoundedJsonPost {
                    provider_id: self.provider_id,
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
            return parse_openai_response_body_with_provider(
                self.provider_id,
                &raw,
                &request.request_id,
                &self.default_model,
            );
        };

        body["stream"] = Value::Bool(true);
        if self.provider_id == "openai" {
            body["stream_options"] = serde_json::json!({ "include_usage": true });
        }
        let mut acc = OpenAiStreamAccumulator::new(
            self.provider_id,
            &request.request_id,
            &self.default_model,
        );
        post_json_streaming_lines(
            BoundedJsonPost {
                provider_id: self.provider_id,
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
    }
}

pub struct OpenAiAdapter {
    wire: OpenAiWireClient,
}

impl std::fmt::Debug for OpenAiAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiAdapter")
            .field("endpoint", &self.wire.endpoint)
            .field("default_model", &self.wire.default_model)
            .finish()
    }
}

impl OpenAiAdapter {
    pub fn new(
        secret_store: Arc<dyn SecretStore>,
        default_model: Option<String>,
        http_cfg: AiHttpConfig,
    ) -> Result<Self, PortError> {
        let wire = OpenAiWireClient::new(OpenAiWireConfig {
            provider_id: "openai",
            endpoint: DEFAULT_OPENAI_ENDPOINT.to_string(),
            default_model: default_model.unwrap_or_else(|| DEFAULT_OPENAI_MODEL.to_string()),
            secret_store,
            secret_key: SecretKey::openai_api_key(),
            missing_key_message:
                "OpenAI API key missing; configure P2A_OPENAI_API_KEY or OS keyring",
            invalid_key_message: "OpenAI API key contains invalid header characters",
            policy: OutboundNetPolicy::cloud_ai_default(),
            http_cfg,
        })?;
        Ok(Self { wire })
    }

    pub fn with_endpoint_and_policy(
        mut self,
        endpoint: impl Into<String>,
        policy: OutboundNetPolicy,
    ) -> Self {
        self.wire.endpoint = endpoint.into();
        self.wire.policy = policy;
        self
    }

    pub fn with_policy(mut self, policy: OutboundNetPolicy) -> Self {
        self.wire.policy = policy;
        self
    }
}

/// Returns `true` for DeepSeek models whose `json_object` constrained decoding
/// can degenerate into repeated whitespace loops (`\r\n\n `) until `max_tokens`.
fn model_avoids_json_object_mode(model: &str) -> bool {
    model.to_ascii_lowercase().contains("deepseek")
}

/// Extracts the bare model identifier after any gateway provider prefix (e.g. `openai/o3-mini`).
fn bare_model_name(model: &str) -> String {
    model
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .to_ascii_lowercase()
}

/// Returns `true` for OpenAI reasoning / newer model families (`o1`, `o3`, `o4-mini`, `gpt-5`)
/// that expect `max_completion_tokens` instead of `max_tokens` (`Wave U8 / P1-4`).
pub fn model_uses_max_completion_tokens(model: &str) -> bool {
    let bare = bare_model_name(model);
    bare == "o1"
        || bare.starts_with("o1-")
        || bare == "o3"
        || bare.starts_with("o3-")
        || bare == "o4-mini"
        || bare.starts_with("o4-mini-")
        || bare == "gpt-5"
        || bare.starts_with("gpt-5-")
        || bare.starts_with("gpt-5.")
}

/// Returns `true` for OpenAI `o1`/`o3`/`o4-mini`/`gpt-5*` models that reject `temperature` (`CORE-P0-3`).
pub fn model_forbids_temperature(model: &str) -> bool {
    let bare = bare_model_name(model);
    bare == "o1"
        || bare.starts_with("o1-")
        || bare == "o3"
        || bare.starts_with("o3-")
        || bare == "o4-mini"
        || bare.starts_with("o4-mini-")
        || bare == "gpt-5"
        || bare.starts_with("gpt-5-")
        || bare.starts_with("gpt-5.")
}

/// Returns `true` for reasoning models supporting the `reasoning_effort` parameter (`CORE-P0-3`).
pub fn model_supports_reasoning_effort(model: &str) -> bool {
    model_uses_max_completion_tokens(model) || model_avoids_json_object_mode(model)
}

/// Pure wire request builder (unit-testable offline).
/// Emits OpenAI multimodal `content` array when `image_attachments` is non-empty.
pub fn build_openai_request_body(request: &AiCompletionRequest, default_model: &str) -> Value {
    let model = request.model.as_deref().unwrap_or(default_model);
    let user_content = if request.image_attachments.is_empty() {
        Value::String(request.user_prompt.clone())
    } else {
        let mut parts = Vec::with_capacity(1 + request.image_attachments.len());
        parts.push(serde_json::json!({
            "type": "text",
            "text": request.user_prompt
        }));
        for img in &request.image_attachments {
            parts.push(serde_json::json!({
                "type": "image_url",
                "image_url": {
                    "url": format!("data:{};base64,{}", img.mime_type, img.base64_data),
                    "detail": "high"
                }
            }));
        }
        Value::Array(parts)
    };
    let mut body = serde_json::json!({
        "model": model,
        "messages": [
            { "role": "system", "content": request.system_prompt },
            { "role": "user", "content": user_content }
        ]
    });
    if !model_forbids_temperature(model) {
        body["temperature"] = serde_json::json!(f64::from(request.temperature_tenths) / 10.0);
    }
    if model_uses_max_completion_tokens(model) {
        body["max_completion_tokens"] = serde_json::json!(request.max_output_tokens);
    } else {
        body["max_tokens"] = serde_json::json!(request.max_output_tokens);
    }
    if model_supports_reasoning_effort(model) {
        if let Some(effort) = request
            .reasoning_effort
            .filter(|e| *e != ReasoningEffort::Auto)
        {
            body["reasoning_effort"] = serde_json::json!(effort.as_str());
        }
    }
    if request.expect_json && !model_avoids_json_object_mode(model) {
        body["response_format"] = serde_json::json!({ "type": "json_object" });
    }
    body
}

impl AiProviderPort for OpenAiAdapter {
    fn provider_id(&self) -> &str {
        self.wire.provider_id
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: self.wire.provider_id.to_string(),
            model_id: self.wire.default_model.clone(),
            supports_structured_json: true,
            supports_vision: true,
            supports_tool_calls: true,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::OnlineRequired,
            data_residency: "openai-cloud".to_string(),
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
            self.wire
                .complete_structured_streaming(request, cancel, observer, delta_sink)
                .await
        })
    }
}
