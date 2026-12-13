//! Pure DTOs and protocol helpers for `ModelProfileService` (`P1-3`).

use std::sync::Arc;

use p2a_ports::{AiProviderPort, ReasoningEffort, SecretKey};
use serde::{Deserialize, Serialize};

/// Minimum allowed explicit profile `max_output_tokens` budget (`Wave U8 / P1-4`).
pub const MIN_MODEL_MAX_OUTPUT_TOKENS: u32 = 512;
/// Maximum allowed explicit profile `max_output_tokens` budget (`Wave U8 / P1-4`).
pub const MAX_MODEL_MAX_OUTPUT_TOKENS: u32 = 65_536;

/// Returns `true` for AI protocols allowed in user-configured custom model profiles.
pub fn is_supported_model_protocol(protocol: &str) -> bool {
    matches!(
        protocol,
        "openai" | "gemini" | "bedrock" | "ollama" | "openai_compatible" | "anthropic_compatible"
    )
}

/// Maps a normalized BYOK provider string to its canonical `SecretKey`.
pub fn byok_provider_secret_key(provider: &str) -> Option<SecretKey> {
    match provider.trim().to_ascii_lowercase().as_str() {
        "openai" => Some(SecretKey::openai_api_key()),
        "gemini" => Some(SecretKey::gemini_api_key()),
        "bedrock" => Some(SecretKey::bedrock_api_key()),
        "openai_compatible" => Some(SecretKey::openai_compatible_api_key()),
        "anthropic_compatible" => Some(SecretKey::anthropic_compatible_api_key()),
        _ => None,
    }
}

/// Request DTO for creating or updating a persistent custom model profile.
#[derive(Debug, Clone, Default)]
pub struct SaveModelProfileRequest {
    pub id: Option<String>,
    pub provider_preset: String,
    pub protocol: String,
    pub model_id: String,
    pub api_key: Option<String>,
    pub clear_api_key: bool,
    pub base_url: Option<String>,
    pub reasoning_effort: Option<String>,
    pub max_output_tokens: Option<u32>,
}

/// Boolean-only BYOK readiness snapshot (NEVER contains secret material).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByokProviderReadiness {
    pub openai: bool,
    pub gemini: bool,
    pub bedrock: bool,
    pub openai_compatible: bool,
    pub anthropic_compatible: bool,
    pub ollama: bool,
    pub mock: bool,
}

/// Active credential source per BYOK provider (`"memory"` | `"keyring"` | `"env"` | `"none"` | `"local"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByokProviderSources {
    pub openai: String,
    pub gemini: String,
    pub bedrock: String,
    pub openai_compatible: String,
    pub anthropic_compatible: String,
    pub ollama: String,
    pub mock: String,
}

/// Combined BYOK session readiness response (zero secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByokStatus {
    pub providers: ByokProviderReadiness,
    pub openai_compatible_base_url: Option<String>,
    pub storage_mode: String,
    pub session_storage_mode: String,
    pub sources: ByokProviderSources,
}

/// Request DTO for probing either a legacy BYOK provider or an inline/saved model profile.
#[derive(Debug, Clone, Default)]
pub struct ProbeModelRequest {
    pub profile_id: Option<String>,
    pub protocol_or_provider: String,
    pub model_id: Option<String>,
    pub base_url: Option<String>,
    pub aws_region: Option<String>,
    pub inline_api_key: Option<String>,
    /// When `true` (legacy `/session/byok/test`), falls back to session/keyring/env secret stores.
    pub use_session_byok_fallback: bool,
}

/// Request DTO for resolving an `AiProviderPort` for AI generation / patching.
#[derive(Debug, Clone, Default)]
pub struct ResolveAiProviderRequest {
    pub model_profile_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub ollama_endpoint: Option<String>,
    pub custom_base_url: Option<String>,
    pub aws_region: Option<String>,
}

/// Resolved `AiProviderPort` paired with the effective model identifier and profile controls.
pub struct ResolvedAiProvider {
    pub provider: Arc<dyn AiProviderPort>,
    pub effective_model: Option<String>,
    pub reasoning_effort: Option<ReasoningEffort>,
    pub max_output_tokens: Option<u32>,
}

impl std::fmt::Debug for ResolvedAiProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedAiProvider")
            .field("provider_id", &self.provider.provider_id())
            .field("effective_model", &self.effective_model)
            .field("reasoning_effort", &self.reasoning_effort)
            .field("max_output_tokens", &self.max_output_tokens)
            .finish()
    }
}
