//! Feature-gated AWS Bedrock adapter placeholder (`#[cfg(feature = "bedrock")]`).
//!
//! Honestly reports unsupported capabilities (`supports_structured_json: false`,
//! `supports_vision: false`, `supports_tool_calls: false`) and returns coded
//! `AI_BEDROCK_UNSUPPORTED` (`PortErrorCategory::NotSupported`) until live SigV4 Bedrock
//! Converse transport is implemented (`AGENTS.md` §4.1, `P1-7`).

use std::sync::Arc;

use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities, AiProviderPort, BoxFuture,
    CancellationCheck, NetworkState, PortError, PortErrorCategory, SecretKey, SecretStore,
};

use crate::ai::http_transport::get_secret_nonblocking;

pub const DEFAULT_BEDROCK_MODEL: &str = "anthropic.claude-3-7-sonnet-20250219-v1:0";
pub const BEDROCK_UNSUPPORTED_ERROR_CODE: &str = "AI_BEDROCK_UNSUPPORTED";

pub struct BedrockAdapter {
    region: String,
    default_model: String,
    secret_store: Arc<dyn SecretStore>,
}

impl std::fmt::Debug for BedrockAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BedrockAdapter")
            .field("region", &self.region)
            .field("default_model", &self.default_model)
            .finish()
    }
}

impl BedrockAdapter {
    pub fn new(
        region: impl Into<String>,
        default_model: Option<String>,
        secret_store: Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            region: region.into(),
            default_model: default_model.unwrap_or_else(|| DEFAULT_BEDROCK_MODEL.to_string()),
            secret_store,
        }
    }
}

impl AiProviderPort for BedrockAdapter {
    fn provider_id(&self) -> &str {
        "bedrock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "bedrock".to_string(),
            model_id: self.default_model.clone(),
            supports_structured_json: false,
            supports_vision: false,
            supports_tool_calls: false,
            max_context_bytes: 0,
            max_output_tokens: 0,
            network_state: NetworkState::OnlineRequired,
            data_residency: format!("aws-bedrock:{}:unsupported", self.region),
        }
    }

    fn complete_structured<'a>(
        &'a self,
        _request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let _token = get_secret_nonblocking(&self.secret_store, SecretKey::bedrock_api_key())
                .await?
                .ok_or_else(|| {
                    PortError::not_configured(
                        "AWS Bedrock credentials not configured; set P2A_BEDROCK_API_KEY or AWS profile",
                    )
                })?;
            Err(PortError::new(
                BEDROCK_UNSUPPORTED_ERROR_CODE,
                PortErrorCategory::NotSupported,
                "AWS Bedrock SigV4 runtime transport is not supported in this build; use openai, openai_compatible, anthropic_compatible, gemini, ollama, or mock",
                false,
            ))
        })
    }
}
