//! AI provider adapters: Mock, OpenAI, OpenAI-compatible, Anthropic-compatible, Gemini, Ollama, probe, and Bedrock.

pub mod anthropic_compatible;
pub mod capabilities;
pub mod gemini;
pub mod mock;
pub mod ollama;
pub mod openai;
pub mod openai_compatible;
pub mod probe;
pub mod probe_handlers;
pub mod registry;
pub(crate) mod registry_builtins;
pub mod streaming_parsers;
pub mod streaming_parsers_ext;

#[cfg(feature = "bedrock")]
pub mod bedrock;

pub use crate::shared::http_transport::{
    classify_http_status, AiHttpConfig, DEFAULT_CONNECT_TIMEOUT_SECS, DEFAULT_MAX_RETRIES,
    DEFAULT_OVERALL_DEADLINE_SECS, DEFAULT_TOTAL_TIMEOUT_SECS, MAX_PROVIDER_RESPONSE_BYTES,
};
pub use anthropic_compatible::{
    build_anthropic_request_body, normalize_anthropic_endpoint, parse_anthropic_response_body,
    AnthropicCompatibleAdapter, ANTHROPIC_API_VERSION, DEFAULT_ANTHROPIC_COMPATIBLE_ENDPOINT,
    DEFAULT_ANTHROPIC_COMPATIBLE_MODEL,
};
pub use gemini::GeminiAdapter;
pub use mock::MockAiAdapter;
pub use ollama::OllamaAdapter;
pub use openai::OpenAiAdapter;
pub use openai_compatible::{
    normalize_openai_compatible_endpoint, OpenAiCompatibleAdapter,
    DEFAULT_OPENAI_COMPATIBLE_ENDPOINT, DEFAULT_OPENAI_COMPATIBLE_MODEL,
};
pub use probe::{
    build_ai_provider_extended_with_policy, normalize_and_validate_ai_endpoint, probe_ai_provider,
    AiProbeResult, DefaultAiProviderFactory, DefaultAiProviderProbe,
};
pub use registry::{
    AiFactoryBuildArgs, AiProviderDescriptor, AiProviderFactoryFn, AiProviderProbeFn,
    AiProviderRegistry,
};

#[cfg(feature = "bedrock")]
pub use bedrock::BedrockAdapter;

/// Compatibility module alias for callers importing `p2a_adapters::ai::factory_probe::*`.
pub mod factory_probe {
    pub use super::probe::{
        build_ai_provider_extended_with_policy, normalize_and_validate_ai_endpoint,
        DefaultAiProviderFactory, DefaultAiProviderProbe,
    };
}
