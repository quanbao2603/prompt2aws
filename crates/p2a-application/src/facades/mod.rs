//! Cohesive narrow domain facades & inbound port traits exposed from `AppServices` (`S2-2`).
//!
//! Splits the legacy `AppServices` god facade into 11 cohesive bounded contexts so inbound
//! `apps/{cli,server,mcp}` depend only on the narrow capabilities they actually invoke.

pub mod ai;
pub mod ai_port;
pub mod auth_model;
pub mod cloud_pricing;
pub mod document_canvas;
pub mod document_command_port;
pub mod document_commands;
pub mod document_queries;
pub mod governance;
mod governance_port;
pub mod pages;
pub mod proposals;
pub mod render_export;
pub mod requests;
pub mod versions;
pub mod workspace_policy;

pub use ai::AiArchitectFacade;
pub use ai_port::AiArchitectPort;
pub use auth_model::{AuthModelFacade, AuthModelPort};
pub use cloud_pricing::{CloudPricingFacade, CloudPricingPort};
pub use document_command_port::DocumentCommandPort;
pub use document_commands::DocumentCommands;
pub use document_queries::{DocumentQueries, DocumentQueryPort};
pub use governance::{GovernanceDriftFacade, GovernanceDriftPort};
pub use pages::{
    PageChangePreviewOutcome, PageChangePreviewRequest, PageCommandPort, PageCommands,
    PagePreviewAction,
};
pub use proposals::{ProposalWorkflowFacade, ProposalWorkflowPort};
pub use render_export::{RenderExportFacade, RenderExportPort};
pub use requests::{
    ApplyTopologyPatchWithApprovalRequest, CommitApprovedProposalInput,
    DeletePageWithApprovalRequest, RestoreVersionWithApprovalRequest, RestoreVersionWithV6CasInput,
    SaveDocumentWithApprovalRequest,
};
pub use versions::{HistoryCursorStateView, VersionHistoryFacade, VersionHistoryPort};
pub use workspace_policy::{WorkspacePolicyFacade, WorkspacePolicyPort};
