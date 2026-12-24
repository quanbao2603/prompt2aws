//! Cohesive narrow domain facades & inbound port traits exposed from `AppServices` (`S2-2`).
//!
//! Splits the legacy `AppServices` god facade into 11 cohesive bounded contexts so inbound
//! `apps/{cli,server,mcp}` depend only on the narrow capabilities they actually invoke.

pub mod ai;
pub mod auth_model;
pub mod cloud_pricing;
mod cloud_pricing_ext;
pub mod document_command_port;
pub mod document_commands;
pub mod document_queries;
pub mod governance;
mod governance_port;
pub mod pages;
pub mod proposals;
pub mod render_export;
pub mod versions;
pub mod workspace_policy;

pub use ai::AiArchitectFacade;
pub use auth_model::{AiArchitectPort, AuthModelFacade, AuthModelPort};
pub use cloud_pricing::{CloudPricingFacade, CloudPricingPort};
pub use document_command_port::{
    ApplyTopologyPatchWithApprovalRequest, CommitApprovedProposalInput,
    DeletePageWithApprovalRequest, DocumentCommandPort,
};
pub use document_commands::{DocumentCommands, SaveDocumentWithApprovalRequest};
pub use document_queries::{DocumentQueries, DocumentQueryPort};
pub use governance::{GovernanceDriftFacade, GovernanceDriftPort};
pub use pages::{
    PageChangePreviewOutcome, PageChangePreviewRequest, PageCommandPort, PageCommands,
    PagePreviewAction,
};
pub use proposals::{ProposalWorkflowFacade, ProposalWorkflowPort};
pub use render_export::{DriftPreviewDiagramOutcome, RenderExportFacade, RenderExportPort};
pub use versions::{
    HistoryCursorStateView, RestoreVersionWithApprovalRequest, RestoreVersionWithV6CasInput,
    VersionHistoryFacade, VersionHistoryPort,
};
pub use workspace_policy::{WorkspacePolicyFacade, WorkspacePolicyPort};
