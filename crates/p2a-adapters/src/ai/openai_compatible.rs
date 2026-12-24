//! SSRF-hardened OpenAI-compatible Chat Completions adapter (OpenRouter, DeepSeek, Groq,
//! LiteLLM, vLLM, or custom HTTPS / localhost gateways) (`AGENTS.md` §4, §7.3, §15).

use std::sync::Arc;

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiExecutionHooks,
    AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck, NetworkState, PortError,
    PortErrorCategory, SecretKey, SecretReader,
};
use p2a_security::OutboundNetPolicy;

use crate::ai::capabilities::model_supports_openai_compatible_vision;
use crate::ai::openai::{model_avoids_json_object_mode, OpenAiWireClient, OpenAiWireConfig};
use crate::shared::http_transport::AiHttpConfig;

pub const DEFAULT_OPENAI_COMPATIBLE_ENDPOINT: &str =
    "https://openrouter.ai/api/v1/chat/completions";
pub const DEFAULT_OPENAI_COMPATIBLE_MODEL: &str = "anthropic/claude-3.7-sonnet";

/// Normalizes a user-supplied base URL into a Chat Completions endpoint without altering
/// explicit `/chat/completions` paths.
pub fn normalize_openai_compatible_endpoint(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return DEFAULT_OPENAI_COMPATIBLE_ENDPOINT.to_string();
    }
    if trimmed.ends_with("/chat/completions") {
        return trimmed.to_string();
    }
    if trimmed.ends_with("/v1") || trimmed.ends_with("/openai/v1") {
        return format!("{trimmed}/chat/completions");
    }
    // If only scheme + host[:port] was provided (no path segment), append `/v1/chat/completions`.
    let after_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"));
    if let Some(rest) = after_scheme {
        if !rest.contains('/') {
            return format!("{trimmed}/v1/chat/completions");
        }
    }
    trimmed.to_string()
}

pub struct OpenAiCompatibleAdapter {
    wire: OpenAiWireClient,
    capabilities_override: Option<AiProviderCapabilities>,
}

impl std::fmt::Debug for OpenAiCompatibleAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiCompatibleAdapter")
            .field("endpoint", &self.wire.endpoint)
            .field("default_model", &self.wire.default_model)
            .finish()
    }
}

impl OpenAiCompatibleAdapter {
    pub fn new(
        secret_store: Arc<dyn SecretReader>,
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
        secret_store: Arc<dyn SecretReader>,
        base_url: Option<String>,
        default_model: Option<String>,
        http_cfg: AiHttpConfig,
        policy: OutboundNetPolicy,
    ) -> Result<Self, PortError> {
        let endpoint = match base_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => normalize_openai_compatible_endpoint(raw),
            None => DEFAULT_OPENAI_COMPATIBLE_ENDPOINT.to_string(),
        };
        policy.validate_url(&endpoint).map_err(|err| {
            PortError::new(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                err.to_string(),
                false,
            )
        })?;
        let wire = OpenAiWireClient::new(OpenAiWireConfig {
            provider_id: "openai_compatible",
            endpoint,
            default_model: default_model
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_OPENAI_COMPATIBLE_MODEL.to_string()),
            secret_store,
            secret_key: SecretKey::provider_api_key("openai_compatible"),
            missing_key_message:
                "OpenAI-compatible API key missing; configure P2A_OPENAI_COMPATIBLE_API_KEY or session BYOK",
            invalid_key_message: "OpenAI-compatible API key contains invalid header characters",
            policy,
            http_cfg,
        })?;
        Ok(Self {
            wire,
            capabilities_override: None,
        })
    }

    /// Overrides the declared capabilities from a model profile/preset.
    pub fn with_capabilities(mut self, capabilities: AiProviderCapabilities) -> Self {
        self.capabilities_override = Some(capabilities);
        self
    }

    pub fn endpoint(&self) -> &str {
        &self.wire.endpoint
    }
}

impl AiProviderPort for OpenAiCompatibleAdapter {
    fn provider_id(&self) -> &str {
        self.wire.provider_id
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        if let Some(ref caps) = self.capabilities_override {
            return caps.clone();
        }
        let is_local = self
            .wire
            .policy
            .validate_url(&self.wire.endpoint)
            .map(|v| v.is_local_loopback)
            .unwrap_or(false);
        AiProviderCapabilities {
            provider_id: self.wire.provider_id.to_string(),
            model_id: self.wire.default_model.clone(),
            supports_structured_json: !model_avoids_json_object_mode(&self.wire.default_model),
            supports_vision: model_supports_openai_compatible_vision(&self.wire.default_model),
            supports_tool_calls: false,
            supports_streaming: true,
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
                "custom-openai-compatible".to_string()
            },
        }
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            self.wire
                .complete_structured_streaming(request, cancel, hooks.observer, hooks.delta_sink)
                .await
        })
    }
}
