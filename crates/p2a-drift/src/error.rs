//! Typed error taxonomy for `p2a-drift` (`AGENTS.md` §11, `P1-4`).

use thiserror::Error;

/// Stable machine-readable error codes for `p2a-drift`.
pub mod drift_error_codes {
    pub const INVALID_INPUT: &str = "DRIFT_INVALID_INPUT";
    pub const PARSE_ERROR: &str = "DRIFT_PARSE_ERROR";
    pub const LIMIT_EXCEEDED: &str = "DRIFT_LIMIT_EXCEEDED";
    pub const SYNC_CONFLICT: &str = "DRIFT_SYNC_CONFLICT";
    pub const FINGERPRINT_FAILED: &str = "DRIFT_FINGERPRINT_FAILED";
}

/// Typed boundary error for SourceGraph normalization, drift comparison, and sync proposals.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DriftError {
    #[error("[DRIFT_INVALID_INPUT] {reason}")]
    InvalidInput { reason: String },

    #[error("[DRIFT_PARSE_ERROR] {reason}")]
    ParseError { reason: String },

    #[error("[DRIFT_LIMIT_EXCEEDED] drift limit '{limit}' exceeded ({actual} > {max})")]
    LimitExceeded {
        limit: &'static str,
        actual: usize,
        max: usize,
    },

    #[error("[DRIFT_SYNC_CONFLICT] {reason}")]
    SyncConflict { reason: String },

    #[error("[DRIFT_FINGERPRINT_FAILED] failed to compute topology fingerprint: {reason}")]
    FingerprintFailed { reason: String },
}

impl DriftError {
    /// Stable machine-readable error code (`AGENTS.md` §11).
    pub const fn code(&self) -> &'static str {
        use drift_error_codes as c;
        match self {
            Self::InvalidInput { .. } => c::INVALID_INPUT,
            Self::ParseError { .. } => c::PARSE_ERROR,
            Self::LimitExceeded { .. } => c::LIMIT_EXCEEDED,
            Self::SyncConflict { .. } => c::SYNC_CONFLICT,
            Self::FingerprintFailed { .. } => c::FINGERPRINT_FAILED,
        }
    }

    /// Whether retrying the same pure drift operation without changing inputs may succeed.
    pub const fn is_retryable(&self) -> bool {
        false
    }
}
