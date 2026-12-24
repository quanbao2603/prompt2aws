//! Pure declarative AI provider metadata registry shared across application & adapters (`S3-4`).
//!
//! Zero OS, network, or HTTP dependencies (`ADR-024`, Gate 1 pure).

use crate::ai::AiProviderCapabilities;
use crate::runtime_workspace::NetworkState;
use crate::security::SecretKey;

/// Static default capabilities template for an AI provider descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AiProviderStaticCapabilities {
    pub supports_structured_json: bool,
    pub supports_vision: bool,
    pub supports_tool_calls: bool,
    pub supports_streaming: bool,
    pub max_context_bytes: usize,
    pub max_output_tokens: u32,
    pub network_state: NetworkState,
    pub data_residency: &'static str,
}

impl AiProviderStaticCapabilities {
    pub fn to_capabilities(self, provider_id: &str, model_id: &str) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: provider_id.to_string(),
            model_id: model_id.to_string(),
            supports_structured_json: self.supports_structured_json,
            supports_vision: self.supports_vision,
            supports_tool_calls: self.supports_tool_calls,
            supports_streaming: self.supports_streaming,
            max_context_bytes: self.max_context_bytes,
            max_output_tokens: self.max_output_tokens,
            network_state: self.network_state,
            data_residency: self.data_residency.to_string(),
        }
    }
}

/// Pure declarative specification for a built-in AI provider/protocol (`S3-4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AiProviderMetadata {
    pub id: &'static str,
    pub protocol: &'static str,
    pub default_model: &'static str,
    pub default_endpoint: Option<&'static str>,
    pub default_capabilities: AiProviderStaticCapabilities,
    pub supports_custom_endpoint: bool,
    pub supports_custom_model_protocol: bool,
    pub api_key_secret_name: Option<&'static str>,
    pub local_default_source: Option<&'static str>,
}

/// Authoritative declarative catalog of built-in AI providers (`S3-4`, OCP SSOT).
pub const BUILTIN_AI_PROVIDERS: &[AiProviderMetadata] = &[
    AiProviderMetadata {
        id: "openai",
        protocol: "openai",
        default_model: "gpt-4.1-mini",
        default_endpoint: Some("https://api.openai.com/v1/chat/completions"),
        default_capabilities: AiProviderStaticCapabilities {
            supports_structured_json: true,
            supports_vision: true,
            supports_tool_calls: false,
            supports_streaming: true,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::OnlineRequired,
            data_residency: "openai-cloud",
        },
        supports_custom_endpoint: false,
        supports_custom_model_protocol: true,
        api_key_secret_name: Some("openai"),
        local_default_source: None,
    },
    AiProviderMetadata {
        id: "gemini",
        protocol: "gemini",
        default_model: "gemini-2.5-flash",
        default_endpoint: Some(
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent",
        ),
        default_capabilities: AiProviderStaticCapabilities {
            supports_structured_json: true,
            supports_vision: true,
            supports_tool_calls: false,
            supports_streaming: true,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 8_192,
            network_state: NetworkState::OnlineRequired,
            data_residency: "google-cloud",
        },
        supports_custom_endpoint: false,
        supports_custom_model_protocol: true,
        api_key_secret_name: Some("gemini"),
        local_default_source: None,
    },
    AiProviderMetadata {
        id: "bedrock",
        protocol: "bedrock",
        default_model: "anthropic.claude-3-5-sonnet-20241022-v2:0",
        default_endpoint: None,
        default_capabilities: AiProviderStaticCapabilities {
            supports_structured_json: false,
            supports_vision: true,
            supports_tool_calls: true,
            supports_streaming: true,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 8_192,
            network_state: NetworkState::OnlineRequired,
            data_residency: "aws-bedrock-region",
        },
        supports_custom_endpoint: false,
        supports_custom_model_protocol: true,
        api_key_secret_name: Some("bedrock"),
        local_default_source: None,
    },
    AiProviderMetadata {
        id: "openai_compatible",
        protocol: "openai_compatible",
        default_model: "anthropic/claude-3.7-sonnet",
        default_endpoint: Some("https://openrouter.ai/api/v1/chat/completions"),
        default_capabilities: AiProviderStaticCapabilities {
            supports_structured_json: true,
            supports_vision: true,
            supports_tool_calls: false,
            supports_streaming: true,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::OnlineRequired,
            data_residency: "custom-openai-compatible",
        },
        supports_custom_endpoint: true,
        supports_custom_model_protocol: true,
        api_key_secret_name: Some("openai_compatible"),
        local_default_source: None,
    },
    AiProviderMetadata {
        id: "anthropic_compatible",
        protocol: "anthropic_compatible",
        default_model: "claude-3-7-sonnet-20250219",
        default_endpoint: Some("https://api.anthropic.com/v1/messages"),
        default_capabilities: AiProviderStaticCapabilities {
            supports_structured_json: false,
            supports_vision: true,
            supports_tool_calls: false,
            supports_streaming: true,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::OnlineRequired,
            data_residency: "custom-anthropic-compatible",
        },
        supports_custom_endpoint: true,
        supports_custom_model_protocol: true,
        api_key_secret_name: Some("anthropic_compatible"),
        local_default_source: None,
    },
    AiProviderMetadata {
        id: "ollama",
        protocol: "ollama",
        default_model: "llama3.1:8b",
        default_endpoint: Some("http://127.0.0.1:11434/api/chat"),
        default_capabilities: AiProviderStaticCapabilities {
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: true,
            max_context_bytes: 128 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-loopback",
        },
        supports_custom_endpoint: true,
        supports_custom_model_protocol: true,
        api_key_secret_name: None,
        local_default_source: Some("local"),
    },
    AiProviderMetadata {
        id: "mock",
        protocol: "mock",
        default_model: "mock-semantic-v1",
        default_endpoint: None,
        default_capabilities: AiProviderStaticCapabilities {
            supports_structured_json: true,
            supports_vision: true,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-offline-mock",
        },
        supports_custom_endpoint: false,
        supports_custom_model_protocol: false,
        api_key_secret_name: None,
        local_default_source: Some("local"),
    },
];

/// Looks up built-in metadata by canonical `id` or `protocol` (case-insensitive).
pub fn find_builtin_ai_provider(id: &str) -> Option<&'static AiProviderMetadata> {
    let norm = id.trim().to_ascii_lowercase();
    BUILTIN_AI_PROVIDERS
        .iter()
        .find(|spec| spec.id == norm || spec.protocol == norm)
}

/// Maps a built-in AI provider identifier to its canonical BYOK [`SecretKey`], if any.
pub fn builtin_ai_provider_secret_key(provider: &str) -> Option<SecretKey> {
    find_builtin_ai_provider(provider)
        .and_then(|spec| spec.api_key_secret_name)
        .map(SecretKey::provider_api_key)
}

/// Returns `true` when `protocol` is allowed for saved/inline custom model profiles.
pub fn is_supported_builtin_model_protocol(protocol: &str) -> bool {
    find_builtin_ai_provider(protocol).is_some_and(|spec| spec.supports_custom_model_protocol)
}
