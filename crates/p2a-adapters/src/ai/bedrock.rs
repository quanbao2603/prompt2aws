//! Feature-gated AWS Bedrock Converse JSON adapter (`#[cfg(feature = "bedrock")]`).

use std::sync::Arc;

use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities, AiProviderPort, BoxFuture,
    CancellationCheck, NetworkState, PortError, SecretKey, SecretStore,
};

pub const DEFAULT_BEDROCK_MODEL: &str = "anthropic.claude-3-7-sonnet-20250219-v1:0";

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
            supports_structured_json: true,
            supports_vision: true,
            supports_tool_calls: true,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 8192,
            network_state: NetworkState::OnlineRequired,
            data_residency: format!("aws-bedrock:{}", self.region),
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
            let _token = self
                .secret_store
                .get_secret(&SecretKey::bedrock_api_key())?
                .ok_or_else(|| {
                    PortError::not_configured(
                        "AWS Bedrock credentials not configured; set P2A_BEDROCK_API_KEY or AWS profile",
                    )
                })?;
            Err(PortError::not_supported(
                "AWS Bedrock SigV4 runtime transport requires AWS SDK feature wiring; use openai/gemini/ollama/mock",
            ))
        })
    }
}
