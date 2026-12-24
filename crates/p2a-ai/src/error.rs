//! Typed AI semantic engine errors (`AGENTS.md` §11).

use p2a_ports::PortError;
use thiserror::Error;

pub mod ai_error_codes {
    pub const RESPONSE_TOO_LARGE: &str = "AI_RESPONSE_TOO_LARGE";
    pub const RESPONSE_TRUNCATED: &str = "AI_RESPONSE_TRUNCATED";
    pub const WIRE_CONTRACT_VIOLATION: &str = "AI_WIRE_CONTRACT_VIOLATION";
    pub const EMPTY_PROMPT: &str = "AI_EMPTY_PROMPT";
    pub const INPUT_TOO_LARGE: &str = "AI_INPUT_TOO_LARGE";
    pub const MODE_BUDGET_EXCEEDED: &str = "AI_MODE_BUDGET_EXCEEDED";
    pub const INVALID_CONFIG: &str = "AI_INVALID_CONFIG";
    pub const EGRESS_BLOCKED: &str = "AI_EGRESS_BLOCKED";
    pub const BUDGET_EXCEEDED: &str = "AI_BUDGET_EXCEEDED";
    pub const DEADLINE_EXCEEDED: &str = "AI_DEADLINE_EXCEEDED";
    pub const PAGE_NOT_FOUND: &str = "AI_PAGE_NOT_FOUND";
    pub const PROVIDER_ERROR: &str = "AI_PROVIDER_ERROR";
    pub const CANCELLED: &str = "AI_CANCELLED";
    pub const SCHEMA_ERROR: &str = "AI_SCHEMA_ERROR";
    pub const INVALID_IMAGE: &str = "AI_INVALID_IMAGE";
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AiError {
    #[error("[{code}] {message}")]
    WireContract { code: &'static str, message: String },

    #[error("[{code}] {message}")]
    InvalidInput { code: &'static str, message: String },

    #[error("[{code}] provider failed: {source}")]
    Provider {
        code: &'static str,
        #[source]
        source: PortError,
    },

    #[error("[{}] operation cancelled", ai_error_codes::CANCELLED)]
    Cancelled,
}

impl AiError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::WireContract { code, .. }
            | Self::InvalidInput { code, .. }
            | Self::Provider { code, .. } => code,
            Self::Cancelled => ai_error_codes::CANCELLED,
        }
    }

    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Provider { source, .. } => source.is_retryable(),
            _ => false,
        }
    }
}
