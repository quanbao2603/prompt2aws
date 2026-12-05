//! Typed application-layer errors for `p2a-application`.

use p2a_ai::AiError;
use p2a_catalog::CatalogError;
use p2a_drift::DriftError;
use p2a_export::ExportError;
use p2a_iac::IacError;
use p2a_layout::LayoutError;
use p2a_ports::PortError;
use p2a_schema::{SchemaError, ValidationReport};
use p2a_security_core::SecurityError;
use p2a_simulation::SimulationError;
use p2a_well_architected::WellArchitectedError;
use thiserror::Error;

/// Typed application error returned by use cases in `p2a-application`.
#[derive(Debug, Error)]
pub enum ApplicationError {
    #[error("architecture validation blocked layout with {} error(s)", report.errors().count())]
    ValidationBlocked { report: ValidationReport },

    #[error("layout engine failed: {0}")]
    Layout(#[from] LayoutError),

    #[error("export failed: {0}")]
    Export(#[from] ExportError),

    #[error("requested page '{page_id}' was not found in the document")]
    PageNotFound { page_id: String },

    #[error("AI semantic engine failed: {0}")]
    Ai(#[from] AiError),

    #[error(
        "Edit Gate conflict: expected revision {expected_revision} ({expected_fingerprint}), found revision {actual_revision} ({actual_fingerprint})"
    )]
    EditGateConflict {
        expected_revision: u64,
        actual_revision: u64,
        expected_fingerprint: String,
        actual_fingerprint: String,
    },

    #[error("approval policy rejected operation: {reason}")]
    ApprovalRejected { reason: String },

    #[error("IaC operation failed: {0}")]
    Iac(#[from] IacError),

    #[error("simulation failed: {0}")]
    Simulation(#[from] SimulationError),

    #[error("drift analysis failed: {0}")]
    Drift(#[from] DriftError),

    #[error("well-architected review failed: {0}")]
    WellArchitected(#[from] WellArchitectedError),

    #[error("security error: {0}")]
    Security(#[from] SecurityError),

    #[error("catalog failed: {0}")]
    Catalog(#[from] CatalogError),

    #[error("schema error: {0}")]
    Schema(#[from] SchemaError),

    #[error("[{code}] {message}")]
    InvalidInput { code: &'static str, message: String },

    #[error("[{code}] {message}")]
    NotFound { code: &'static str, message: String },

    #[error("[{code}] {message}")]
    Conflict { code: &'static str, message: String },

    #[error("port error: {0}")]
    Port(#[from] PortError),
}

impl ApplicationError {
    pub fn code(&self) -> &'static str {
        self.error_code()
    }

    pub fn error_code(&self) -> &'static str {
        match self {
            Self::ValidationBlocked { .. } => "APP_VALIDATION_BLOCKED",
            Self::Layout(err) => err.error_code(),
            Self::Export(err) => err.error_code(),
            Self::PageNotFound { .. } => "APP_PAGE_NOT_FOUND",
            Self::Ai(err) => err.code(),
            Self::EditGateConflict { .. } => "APP_EDIT_GATE_CONFLICT",
            Self::ApprovalRejected { .. } => "APP_APPROVAL_REJECTED",
            Self::Iac(err) => err.code(),
            Self::Simulation(err) => err.code(),
            Self::Drift(err) => err.code(),
            Self::WellArchitected(err) => err.code(),
            Self::Security(err) => err.code(),
            Self::Catalog(err) => err.code(),
            Self::Schema(err) => err.code(),
            Self::InvalidInput { code, .. }
            | Self::NotFound { code, .. }
            | Self::Conflict { code, .. } => code,
            Self::Port(err) => err.code(),
        }
    }

    pub fn is_retryable(&self) -> bool {
        match self {
            Self::ValidationBlocked { .. }
            | Self::PageNotFound { .. }
            | Self::EditGateConflict { .. }
            | Self::ApprovalRejected { .. }
            | Self::Schema(_)
            | Self::InvalidInput { .. }
            | Self::NotFound { .. }
            | Self::Conflict { .. } => false,
            Self::Iac(err) => err.is_retryable(),
            Self::Simulation(err) => err.is_retryable(),
            Self::Drift(err) => err.is_retryable(),
            Self::WellArchitected(err) => err.is_retryable(),
            Self::Security(err) => err.is_retryable(),
            Self::Catalog(err) => err.is_retryable(),
            Self::Layout(err) => err.is_retryable(),
            Self::Export(err) => err.is_retryable(),
            Self::Ai(err) => err.is_retryable(),
            Self::Port(err) => err.is_retryable(),
        }
    }
}
