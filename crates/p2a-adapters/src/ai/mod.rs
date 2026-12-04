//! AI provider adapters: Mock, OpenAI, OpenAI-compatible, Gemini, Ollama, probe, and Bedrock.

pub mod common;
pub mod gemini;
pub mod mock;
pub mod ollama;
pub mod openai;
pub mod openai_compatible;
pub mod probe;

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
pub use openai_compatible::{
    normalize_openai_compatible_endpoint, OpenAiCompatibleAdapter,
    DEFAULT_OPENAI_COMPATIBLE_ENDPOINT, DEFAULT_OPENAI_COMPATIBLE_MODEL,
};
pub use probe::{probe_ai_provider, AiProbeResult};

#[cfg(feature = "bedrock")]
pub use bedrock::BedrockAdapter;
