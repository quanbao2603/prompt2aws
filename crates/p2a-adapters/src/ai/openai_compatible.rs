//! SSRF-hardened OpenAI-compatible Chat Completions adapter (OpenRouter, DeepSeek, Groq,
//! LiteLLM, vLLM, or custom HTTPS / localhost gateways) (`AGENTS.md` §4, §7.3, §15).

use std::sync::Arc;

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities,
    AiProviderPort, BoxFuture, CancellationCheck, NetworkState, PortError, PortErrorCategory,
    SecretKey, SecretStore,
};
use p2a_security::OutboundNetPolicy;
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE};

use crate::ai::common::{build_http_client, post_json_bounded, AiHttpConfig};
use crate::ai::openai::{build_openai_request_body, parse_openai_response_body_with_provider};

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
    endpoint: String,
    default_model: String,
    secret_store: Arc<dyn SecretStore>,
    policy: OutboundNetPolicy,
    http_cfg: AiHttpConfig,
    client: reqwest::Client,
}

impl std::fmt::Debug for OpenAiCompatibleAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiCompatibleAdapter")
            .field("endpoint", &self.endpoint)
            .field("default_model", &self.default_model)
            .finish()
    }
}

impl OpenAiCompatibleAdapter {
    pub fn new(
        secret_store: Arc<dyn SecretStore>,
        base_url: Option<String>,
        default_model: Option<String>,
        http_cfg: AiHttpConfig,
    ) -> Result<Self, PortError> {
        let endpoint = match base_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => normalize_openai_compatible_endpoint(raw),
            None => DEFAULT_OPENAI_COMPATIBLE_ENDPOINT.to_string(),
        };
        let policy = OutboundNetPolicy::for_openai_compatible();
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
                .unwrap_or_else(|| DEFAULT_OPENAI_COMPATIBLE_MODEL.to_string()),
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

impl AiProviderPort for OpenAiCompatibleAdapter {
    fn provider_id(&self) -> &str {
        "openai_compatible"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        let is_local = self
            .policy
            .validate_url(&self.endpoint)
            .map(|v| v.is_local_loopback)
            .unwrap_or(false);
        AiProviderCapabilities {
            provider_id: "openai_compatible".to_string(),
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
                "custom-openai-compatible".to_string()
            },
        }
    }

    fn complete_structured<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            let api_key = self
                .secret_store
                .get_secret(&SecretKey::openai_compatible_api_key())?
                .ok_or_else(|| {
                    PortError::not_configured(
                        "OpenAI-compatible API key missing; configure P2A_OPENAI_COMPATIBLE_API_KEY or session BYOK",
                    )
                })?;

            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            let auth_val = HeaderValue::from_str(&format!("Bearer {}", api_key.expose_secret()))
                .map_err(|_| {
                    PortError::new(
                        port_error_codes::AUTH_FAILED,
                        PortErrorCategory::Auth,
                        "OpenAI-compatible API key contains invalid header characters",
                        false,
                    )
                })?;
            headers.insert(AUTHORIZATION, auth_val);

            let body = build_openai_request_body(&request, &self.default_model);
            let raw = post_json_bounded(
                "openai_compatible",
                &self.client,
                &self.policy,
                &self.http_cfg,
                &self.endpoint,
                headers,
                &body,
                cancel,
            )
            .await?;

            parse_openai_response_body_with_provider(
                "openai_compatible",
                &raw,
                &request.request_id,
                &self.default_model,
            )
        })
    }
}
