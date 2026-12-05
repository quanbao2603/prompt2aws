//! Data-egress and multi-dimensional resource budget policy for AI calls (`refactor.md` §4 R7).

use p2a_ports::{AiProviderPort, NetworkState};
use serde::{Deserialize, Serialize};

use crate::error::{ai_error_codes, AiError};

/// Data-egress and multi-dimensional resource budget policy for AI calls (`refactor.md` §4 R7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiEgressPolicy {
    /// When `false`, remote cloud providers (`requires_network == true`) are strictly blocked.
    pub online_allowed: bool,
    /// Optional provider allowlist (empty means any provider satisfying `online_allowed`).
    #[serde(default)]
    pub allowed_providers: Vec<String>,
    /// Optional model allowlist (empty means any model).
    #[serde(default)]
    pub allowed_models: Vec<String>,
    /// Optional data-residency requirement (e.g. `"local-only"`, `"us"`, `"eu"`).
    #[serde(default)]
    pub data_residency: Option<String>,
    /// Hard maximum wire context payload size in bytes.
    pub max_context_bytes: usize,
    /// Cumulative token ceiling across all self-healing rounds in one request.
    pub max_total_tokens: u32,
}

impl Default for AiEgressPolicy {
    fn default() -> Self {
        Self {
            online_allowed: true,
            allowed_providers: Vec::new(),
            allowed_models: Vec::new(),
            data_residency: None,
            max_context_bytes: 256 * 1024,
            max_total_tokens: 32_768,
        }
    }
}

impl AiEgressPolicy {
    /// Strict local/offline-only policy forbidding any external cloud AI egress.
    pub fn offline_only() -> Self {
        Self {
            online_allowed: false,
            data_residency: Some("local-only".to_string()),
            ..Default::default()
        }
    }

    /// Validates that `provider` and requested `model` comply with this egress policy.
    pub fn check_provider(
        &self,
        provider: &dyn AiProviderPort,
        requested_model: Option<&str>,
    ) -> Result<(), AiError> {
        let caps = provider.capabilities();
        let pid = provider.provider_id();
        let model = requested_model.unwrap_or(&caps.model_id);
        let requires_online = caps.network_state == NetworkState::OnlineRequired;

        if !self.online_allowed && requires_online {
            return Err(AiError::InvalidInput {
                code: ai_error_codes::EGRESS_BLOCKED,
                message: format!(
                    "AI egress policy blocks online provider '{pid}' in offline-only mode"
                ),
            });
        }
        if self
            .data_residency
            .as_deref()
            .is_some_and(|r| r.eq_ignore_ascii_case("local-only"))
            && requires_online
        {
            return Err(AiError::InvalidInput {
                code: ai_error_codes::EGRESS_BLOCKED,
                message: format!("data_residency=local-only blocks remote provider '{pid}'"),
            });
        }
        if !self.allowed_providers.is_empty()
            && !self
                .allowed_providers
                .iter()
                .any(|p| p.eq_ignore_ascii_case(pid))
        {
            return Err(AiError::InvalidInput {
                code: ai_error_codes::EGRESS_BLOCKED,
                message: format!("provider '{pid}' is not in allowed_providers policy"),
            });
        }
        if !self.allowed_models.is_empty()
            && !self
                .allowed_models
                .iter()
                .any(|m| m.eq_ignore_ascii_case(model))
        {
            return Err(AiError::InvalidInput {
                code: ai_error_codes::EGRESS_BLOCKED,
                message: format!("model '{model}' is not in allowed_models policy"),
            });
        }
        Ok(())
    }
}
