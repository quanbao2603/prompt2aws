//! Typed error taxonomy for `p2a-well-architected` (`AGENTS.md` §11, `P1-4`).

use thiserror::Error;

/// Stable machine-readable error codes for `p2a-well-architected`.
pub mod well_architected_error_codes {
    pub const INVALID_INPUT: &str = "WA_INVALID_INPUT";
    pub const FINGERPRINT_FAILED: &str = "WA_FINGERPRINT_FAILED";
    pub const RULE_EVALUATION_FAILED: &str = "WA_RULE_EVALUATION_FAILED";
    pub const INVALID_WAIVER: &str = "WA_INVALID_WAIVER";
}

/// Typed boundary error for Well-Architected 6-pillar reviews and guardrails.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WellArchitectedError {
    #[error("[WA_INVALID_INPUT] {reason}")]
    InvalidInput { reason: String },

    #[error("[WA_FINGERPRINT_FAILED] failed to compute topology fingerprint: {reason}")]
    FingerprintFailed { reason: String },

    #[error("[WA_RULE_EVALUATION_FAILED] rule '{rule_id}' evaluation failed: {reason}")]
    RuleEvaluationFailed { rule_id: String, reason: String },

    #[error("[WA_INVALID_WAIVER] invalid policy waiver '{waiver_id}': {reason}")]
    InvalidWaiver { waiver_id: String, reason: String },
}

impl WellArchitectedError {
    /// Stable machine-readable error code (`AGENTS.md` §11).
    pub const fn code(&self) -> &'static str {
        use well_architected_error_codes as c;
        match self {
            Self::InvalidInput { .. } => c::INVALID_INPUT,
            Self::FingerprintFailed { .. } => c::FINGERPRINT_FAILED,
            Self::RuleEvaluationFailed { .. } => c::RULE_EVALUATION_FAILED,
            Self::InvalidWaiver { .. } => c::INVALID_WAIVER,
        }
    }

    /// Whether retrying the same pure review operation without changing inputs may succeed.
    pub const fn is_retryable(&self) -> bool {
        false
    }
}
