use p2a_schema::ValidationReport;
use thiserror::Error;

/// Typed boundary error returned by `p2a-layout`.
///
/// Every variant exposes a stable machine-readable `error_code()` and a
/// `is_retryable()` classification per `.agents/AGENTS.md` §11.
#[derive(Debug, Error)]
pub enum LayoutError {
    #[error("topology precondition failed with {} blocking error(s)", report.errors().count())]
    InvalidTopology { report: ValidationReport },

    #[error("page '{page_id}' was not found in document")]
    PageNotFound { page_id: String },

    #[error("invalid layout options: {reason}")]
    InvalidOptions { reason: &'static str },

    #[error("layout limit '{limit}' exceeded ({actual} > {max})")]
    LimitExceeded {
        limit: &'static str,
        actual: usize,
        max: usize,
    },

    #[error("layout computation was cancelled by caller")]
    Cancelled,

    #[error("internal layout invariant violated: {detail}")]
    InternalInvariant { detail: &'static str },
}

impl LayoutError {
    /// Stable machine-readable error code.
    pub const fn error_code(&self) -> &'static str {
        match self {
            Self::InvalidTopology { .. } => "LAYOUT_INVALID_TOPOLOGY",
            Self::PageNotFound { .. } => "LAYOUT_PAGE_NOT_FOUND",
            Self::InvalidOptions { .. } => "LAYOUT_INVALID_OPTIONS",
            Self::LimitExceeded { .. } => "LAYOUT_LIMIT_EXCEEDED",
            Self::Cancelled => "LAYOUT_CANCELLED",
            Self::InternalInvariant { .. } => "LAYOUT_INTERNAL_INVARIANT",
        }
    }

    /// Whether retrying the operation later may succeed without modifying input.
    pub const fn is_retryable(&self) -> bool {
        matches!(self, Self::Cancelled)
    }
}
