//! Pure `AiProviderPort` contract (zero HTTP/Tokio dependency, WASM-compatible).

use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};

use crate::cancellation::CancellationCheck;
use crate::error::PortError;
use crate::network::NetworkState;

/// Runtime-independent boxed future for async hexagonal ports.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Declared capabilities and residency metadata recorded on every AI proposal/audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiProviderCapabilities {
    pub provider_id: String,
    pub model_id: String,
    pub supports_structured_json: bool,
    pub supports_vision: bool,
    pub supports_tool_calls: bool,
    pub max_context_bytes: usize,
    pub max_output_tokens: u32,
    pub network_state: NetworkState,
    pub data_residency: String,
}

/// Redacted, bounded structured completion request sent to an AI provider adapter.
///
/// Providers NEVER receive raw `ArchitectureDocument`, `layout_overrides`, Draw.io XML,
/// or unredacted secrets (`AGENTS.md` §5 & §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiCompletionRequest {
    pub request_id: String,
    pub model: Option<String>,
    pub system_prompt: String,
    pub user_prompt: String,
    pub max_output_tokens: u32,
    pub temperature_tenths: u8,
    pub expect_json: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub total_tokens: Option<u32>,
}

/// Raw textual JSON payload returned by an AI provider before `p2a-schema` wire firewalling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiCompletionResponse {
    pub provider_id: String,
    pub model_id: String,
    pub request_id: String,
    pub content: String,
    pub usage: TokenUsage,
}

/// Single-purpose outbound port for structured LLM completions.
pub trait AiProviderPort: Send + Sync {
    fn provider_id(&self) -> &str;
    fn capabilities(&self) -> AiProviderCapabilities;

    fn complete_structured<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>>;
}
