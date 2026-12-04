//! AI provider adapters: Mock, OpenAI, OpenAI-compatible, Anthropic-compatible, Gemini, Ollama, probe, and Bedrock.

pub mod anthropic_compatible;
pub mod common;
pub mod gemini;
pub mod mock;
pub mod ollama;
pub mod openai;
pub mod openai_compatible;
pub mod probe;

#[cfg(feature = "bedrock")]
pub mod bedrock;

pub use anthropic_compatible::{
    build_anthropic_request_body, normalize_anthropic_endpoint, parse_anthropic_response_body,
    AnthropicCompatibleAdapter, ANTHROPIC_API_VERSION, DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT,
    DEFAULT_ANTHROPIC_COMPATIBLE_MODEL,
};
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
