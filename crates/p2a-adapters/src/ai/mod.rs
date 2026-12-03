//! AI provider adapters: Mock, OpenAI, Gemini, Ollama, and feature-gated Bedrock.

pub mod common;
pub mod gemini;
pub mod mock;
pub mod ollama;
pub mod openai;

#[cfg(feature = "bedrock")]
pub mod bedrock;

pub use common::{
    classify_http_status, AiHttpConfig, DEFAULT_CONNECT_TIMEOUT_SECS, DEFAULT_MAX_RETRIES,
    DEFAULT_TOTAL_TIMEOUT_SECS, MAX_PROVIDER_RESPONSE_BYTES,
};
pub use gemini::GeminiAdapter;
pub use mock::MockAiAdapter;
pub use ollama::OllamaAdapter;
pub use openai::OpenAiAdapter;

#[cfg(feature = "bedrock")]
pub use bedrock::BedrockAdapter;
