//! Typed errors and stable error codes for `p2a-simulation` (`AGENTS.md` §11).

use thiserror::Error;

/// Stable machine-readable error codes for `p2a-simulation` (`AGENTS.md` §11).
pub mod simulation_error_codes {
    pub const PAGE_NOT_FOUND: &str = "SIM_PAGE_NOT_FOUND";
    pub const INVALID_CONFIG: &str = "SIM_INVALID_CONFIG";
    pub const INTERNAL: &str = "SIM_INTERNAL";
}

#[derive(Debug, Error)]
pub enum SimulationError {
    #[error("[SIM_PAGE_NOT_FOUND] page '{page_id}' not found")]
    PageNotFound { page_id: String },

    #[error("[SIM_INVALID_CONFIG] {reason}")]
    InvalidConfig { reason: String },

    #[error("[SIM_INTERNAL] {message}")]
    Internal { message: String },
}

impl SimulationError {
    /// Stable machine-readable error code (`AGENTS.md` §11).
    pub const fn code(&self) -> &'static str {
        use simulation_error_codes as c;
        match self {
            Self::PageNotFound { .. } => c::PAGE_NOT_FOUND,
            Self::InvalidConfig { .. } => c::INVALID_CONFIG,
            Self::Internal { .. } => c::INTERNAL,
        }
    }

    /// Whether retrying the same pure deterministic simulation without changing inputs may succeed.
    pub const fn is_retryable(&self) -> bool {
        false
    }
}
