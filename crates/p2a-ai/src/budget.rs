//! Data-egress policy, multi-dimensional budget tracking, and pure run clock (`refactor.md` §4 R7, `ADR-022`).

use std::sync::Arc;

use p2a_ports::{
    AiProviderCapabilities, AiProviderPort, ClockPort, FixedClock, NetworkState, TokenUsage,
};
use serde::{Deserialize, Serialize};

use crate::error::{ai_error_codes, AiError};
use crate::spec::{SpecTier, LONG_SPEC_DEFAULT_OUTPUT_TOKENS};

pub(crate) fn usage_token_count(usage: &TokenUsage) -> u32 {
    let io_sum = usage
        .input_tokens
        .unwrap_or(0)
        .saturating_add(usage.output_tokens.unwrap_or(0));
    io_sum.max(usage.total_tokens.unwrap_or(0))
}

/// Pure run-relative clock wrapper measuring elapsed milliseconds from run start (`ADR-022`).
#[derive(Clone)]
pub(crate) struct RunClock {
    clock: Arc<dyn ClockPort>,
    start_ms: u64,
}

impl std::fmt::Debug for RunClock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunClock")
            .field("start_ms", &self.start_ms)
            .finish()
    }
}

impl RunClock {
    pub(crate) fn from_optional(clock: Option<&Arc<dyn ClockPort>>) -> Self {
        match clock {
            Some(c) => {
                let start_ms = c.now_monotonic_ms();
                Self {
                    clock: Arc::clone(c),
                    start_ms,
                }
            }
            None => Self {
                clock: Arc::new(FixedClock::zero()),
                start_ms: 0,
            },
        }
    }

    pub(crate) fn elapsed_ms(&self) -> u64 {
        self.clock.now_monotonic_ms().saturating_sub(self.start_ms)
    }
}

impl ClockPort for RunClock {
    fn now_monotonic_ms(&self) -> u64 {
        self.elapsed_ms()
    }

    fn now_unix_secs(&self) -> u64 {
        self.clock.now_unix_secs()
    }
}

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

    /// Interactive policy without a cumulative token ceiling (`max_total_tokens = 0`);
    /// requests remain bounded by `max_heal_rounds`, `max_output_tokens`, and `deadline_ms`.
    pub fn unbounded_tokens() -> Self {
        Self {
            max_total_tokens: 0,
            ..Default::default()
        }
    }

    /// Candidate egress budget policy for Long/UltraLong specifications (still clamped by provider
    /// capabilities, `LongSpecAdmissionPolicy`, and global deadline — never an unconditional 131K default).
    pub fn for_long_spec() -> Self {
        Self {
            max_context_bytes: 256 * 1024,
            max_total_tokens: 65_536,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LongSpecAdmissionPolicy {
    pub max_output_tokens_ceiling: u32,
    pub max_total_tokens_ceiling: u32,
    pub max_context_bytes_ceiling: usize,
    pub max_response_bytes: usize,
    pub deadline_ms: u64,
}

impl Default for LongSpecAdmissionPolicy {
    fn default() -> Self {
        Self {
            max_output_tokens_ceiling: LONG_SPEC_DEFAULT_OUTPUT_TOKENS,
            max_total_tokens_ceiling: 65_536,
            max_context_bytes_ceiling: 256 * 1024,
            max_response_bytes: crate::parser::MAX_AI_RESPONSE_BYTES,
            deadline_ms: 345_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveLongSpecBudget {
    pub tier: SpecTier,
    pub requested_output_tokens: u32,
    pub effective_output_tokens: u32,
    pub provider_max_output_tokens: u32,
    pub provider_max_context_bytes: usize,
    pub effective_max_context_bytes: usize,
    pub stage_budget_tokens: u32,
    pub cumulative_used_tokens: u32,
    pub max_total_tokens: u32,
    pub max_response_bytes: usize,
    pub deadline_ms: u64,
}

/// Computes an honest, capability-clamped budget without hardcoding unverified 131K defaults.
pub fn compute_effective_long_spec_budget(
    tier: SpecTier,
    requested_output_tokens: u32,
    has_images: bool,
    caps: &AiProviderCapabilities,
    egress: &AiEgressPolicy,
    admission: &LongSpecAdmissionPolicy,
    deadline_override_ms: Option<u64>,
) -> EffectiveLongSpecBudget {
    let desired_output = if has_images {
        requested_output_tokens.max(LONG_SPEC_DEFAULT_OUTPUT_TOKENS)
    } else if matches!(tier, SpecTier::Long | SpecTier::UltraLong)
        && requested_output_tokens == 4096
    {
        LONG_SPEC_DEFAULT_OUTPUT_TOKENS
    } else {
        requested_output_tokens
    };

    let cap_out = if caps.max_output_tokens > 0 {
        caps.max_output_tokens
    } else {
        u32::MAX
    };
    let default_total_tokens = AiEgressPolicy::default().max_total_tokens;
    let candidate_total_tokens = if (matches!(tier, SpecTier::Long | SpecTier::UltraLong)
        || has_images)
        && egress.max_total_tokens == default_total_tokens
    {
        AiEgressPolicy::for_long_spec().max_total_tokens
    } else {
        egress.max_total_tokens
    };
    let max_total_tokens = if candidate_total_tokens == 0 {
        0
    } else {
        candidate_total_tokens.min(admission.max_total_tokens_ceiling)
    };
    let mut effective_output_tokens = desired_output
        .min(cap_out)
        .min(admission.max_output_tokens_ceiling);
    if max_total_tokens > 0 {
        effective_output_tokens = effective_output_tokens.min(max_total_tokens);
    }

    let prov_ctx = if caps.max_context_bytes > 0 {
        caps.max_context_bytes
    } else {
        usize::MAX
    };
    let effective_max_context_bytes = egress
        .max_context_bytes
        .min(admission.max_context_bytes_ceiling)
        .min(prov_ctx);

    EffectiveLongSpecBudget {
        tier,
        requested_output_tokens,
        effective_output_tokens,
        provider_max_output_tokens: caps.max_output_tokens,
        provider_max_context_bytes: caps.max_context_bytes,
        effective_max_context_bytes,
        stage_budget_tokens: effective_output_tokens,
        cumulative_used_tokens: 0,
        max_total_tokens,
        max_response_bytes: admission.max_response_bytes,
        deadline_ms: deadline_override_ms.unwrap_or(admission.deadline_ms),
    }
}

/// Enforces monotonic deadline and cumulative token budget across retries/healing stages.
#[derive(Debug, Clone)]
pub struct MonotonicBudgetTracker {
    pub budget: EffectiveLongSpecBudget,
    pub max_elapsed_ms: u64,
}

impl MonotonicBudgetTracker {
    pub fn new(budget: EffectiveLongSpecBudget) -> Self {
        Self {
            budget,
            max_elapsed_ms: 0,
        }
    }

    pub fn record_elapsed_and_check(
        &mut self,
        stage: &str,
        elapsed_ms: u64,
    ) -> Result<(), AiError> {
        self.max_elapsed_ms = self.max_elapsed_ms.max(elapsed_ms);
        if self.budget.deadline_ms > 0 && self.max_elapsed_ms >= self.budget.deadline_ms {
            return Err(AiError::InvalidInput {
                code: ai_error_codes::DEADLINE_EXCEEDED,
                message: format!(
                    "AI deadline exceeded at stage '{stage}' ({}ms >= {}ms, cumulative_tokens={})",
                    self.max_elapsed_ms,
                    self.budget.deadline_ms,
                    self.budget.cumulative_used_tokens
                ),
            });
        }
        Ok(())
    }

    pub fn check_pre_round(&mut self, stage: &str, elapsed_ms: u64) -> Result<(), AiError> {
        self.record_elapsed_and_check(stage, elapsed_ms)?;
        if self.budget.max_total_tokens > 0
            && self.budget.cumulative_used_tokens >= self.budget.max_total_tokens
        {
            return Err(AiError::InvalidInput {
                code: ai_error_codes::BUDGET_EXCEEDED,
                message: format!(
                    "cumulative AI token budget exhausted at stage '{stage}' ({} >= {})",
                    self.budget.cumulative_used_tokens, self.budget.max_total_tokens
                ),
            });
        }
        Ok(())
    }

    pub fn record_tokens(&mut self, added_tokens: u32) -> u32 {
        self.budget.cumulative_used_tokens = self
            .budget
            .cumulative_used_tokens
            .saturating_add(added_tokens);
        self.budget.cumulative_used_tokens
    }
}
