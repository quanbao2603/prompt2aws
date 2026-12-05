//! Typed errors and stable error codes for `p2a-iac` (`AGENTS.md` §11).

use p2a_schema::ValidationReport;
use thiserror::Error;

/// Stable machine-readable error codes for `p2a-iac` (`AGENTS.md` §11).
pub mod iac_error_codes {
    pub const VALIDATION_BLOCKED: &str = "IAC_VALIDATION_BLOCKED";
    pub const SECRET_HYGIENE_BLOCKED: &str = "IAC_SECRET_HYGIENE_BLOCKED";
    pub const DEPENDENCY_CYCLE: &str = "IAC_DEPENDENCY_CYCLE";
    pub const PAGE_NOT_FOUND: &str = "IAC_PAGE_NOT_FOUND";
    pub const INVALID_INPUT: &str = "IAC_INVALID_INPUT";
    pub const PARSE_ERROR: &str = "IAC_PARSE_ERROR";
    pub const LIMIT_EXCEEDED: &str = "IAC_LIMIT_EXCEEDED";
    pub const INTERNAL: &str = "IAC_INTERNAL";
}

#[derive(Debug, Error)]
pub enum IacError {
    #[error("[IAC_VALIDATION_BLOCKED] validation blocked Terraform generation with {} error(s)", report.errors().count())]
    ValidationBlocked { report: ValidationReport },

    #[error("[IAC_SECRET_HYGIENE_BLOCKED] plaintext secret detected in {location}; use secret references or variables without defaults")]
    SecretDetected { location: String },

    #[error("[IAC_DEPENDENCY_CYCLE] circular iac_dependency detected involving: {cycle_nodes}")]
    DependencyCycle { cycle_nodes: String },

    #[error("[IAC_PAGE_NOT_FOUND] page '{page_id}' not found")]
    PageNotFound { page_id: String },

    #[error("[IAC_INVALID_INPUT] {reason}")]
    InvalidInput { reason: String },

    #[error("[IAC_PARSE_ERROR] failed to parse {format}: {reason}")]
    ParseError {
        format: &'static str,
        reason: String,
    },

    #[error("[IAC_LIMIT_EXCEEDED] IaC limit '{limit}' exceeded ({actual} > {max})")]
    LimitExceeded {
        limit: &'static str,
        actual: usize,
        max: usize,
    },

    #[error("[IAC_INTERNAL] {message}")]
    Internal { message: String },
}

impl IacError {
    /// Stable machine-readable error code (`AGENTS.md` §11).
    pub const fn code(&self) -> &'static str {
        use iac_error_codes as c;
        match self {
            Self::ValidationBlocked { .. } => c::VALIDATION_BLOCKED,
            Self::SecretDetected { .. } => c::SECRET_HYGIENE_BLOCKED,
            Self::DependencyCycle { .. } => c::DEPENDENCY_CYCLE,
            Self::PageNotFound { .. } => c::PAGE_NOT_FOUND,
            Self::InvalidInput { .. } => c::INVALID_INPUT,
            Self::ParseError { .. } => c::PARSE_ERROR,
            Self::LimitExceeded { .. } => c::LIMIT_EXCEEDED,
            Self::Internal { .. } => c::INTERNAL,
        }
    }

    /// Whether retrying the same pure offline IaC operation without changing inputs may succeed.
    pub const fn is_retryable(&self) -> bool {
        false
    }
}
