//! Pure DTOs and protocol helpers for `ModelProfileService` (`P1-3`).

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_ports::{
    builtin_ai_provider_secret_key, is_supported_builtin_model_protocol, AiProviderPort,
    ReasoningEffort, SecretKey,
};
use serde::{Deserialize, Serialize};

/// Minimum allowed explicit profile `max_output_tokens` budget (`Wave U8 / P1-4`).
pub const MIN_MODEL_MAX_OUTPUT_TOKENS: u32 = 512;
/// Maximum allowed explicit profile `max_output_tokens` budget (`Wave U8 / P1-4`).
pub const MAX_MODEL_MAX_OUTPUT_TOKENS: u32 = 65_536;

/// Returns `true` for AI protocols allowed in user-configured custom model profiles.
pub fn is_supported_model_protocol(protocol: &str) -> bool {
    is_supported_builtin_model_protocol(protocol)
}

/// Maps a normalized BYOK provider string to its canonical `SecretKey`.
pub fn byok_provider_secret_key(provider: &str) -> Option<SecretKey> {
    builtin_ai_provider_secret_key(provider)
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
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ByokProviderReadiness(pub BTreeMap<String, bool>);

impl ByokProviderReadiness {
    pub fn is_ready(&self, provider: &str) -> bool {
        self.0.get(provider).copied().unwrap_or(false)
    }

    pub fn set(&mut self, provider: impl Into<String>, ready: bool) {
        self.0.insert(provider.into(), ready);
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &bool)> {
        self.0.iter()
    }
}

/// Active credential source per BYOK provider (`"memory"` | `"keyring"` | `"env"` | `"none"` | `"local"`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ByokProviderSources(pub BTreeMap<String, String>);

impl ByokProviderSources {
    pub fn source_of(&self, provider: &str) -> &str {
        self.0.get(provider).map(String::as_str).unwrap_or("none")
    }

    pub fn set(&mut self, provider: impl Into<String>, source: impl Into<String>) {
        self.0.insert(provider.into(), source.into());
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &String)> {
        self.0.iter()
    }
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
    /// Optional thinking / reasoning effort override honored during connectivity probes.
    pub reasoning_effort: Option<ReasoningEffort>,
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

/// Outcome returned by [`crate::facades::AuthModelFacade::auth_delete_secret`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthDeleteOutcome {
    pub provider: String,
    pub still_present_in_store: bool,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byok_provider_newtypes_preserve_flat_json_wire_format_and_helpers() {
        let mut providers = ByokProviderReadiness::default();
        providers.set("openai", true);
        providers.set("ollama", true);
        let mut sources = ByokProviderSources::default();
        sources.set("openai", "memory");
        sources.set("ollama", "local");

        assert!(providers.is_ready("openai"));
        assert!(!providers.is_ready("gemini"));
        assert_eq!(sources.source_of("openai"), "memory");
        assert_eq!(sources.source_of("gemini"), "none");

        let p_json = serde_json::to_value(&providers).unwrap_or(serde_json::Value::Null);
        assert_eq!(p_json["openai"], serde_json::json!(true));
        assert_eq!(p_json["ollama"], serde_json::json!(true));
        let s_json = serde_json::to_value(&sources).unwrap_or(serde_json::Value::Null);
        assert_eq!(s_json["openai"], serde_json::json!("memory"));
        assert_eq!(s_json["ollama"], serde_json::json!("local"));
    }
}
