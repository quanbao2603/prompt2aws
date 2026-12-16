//! Cohesive runtime run & 5-kind human-in-the-loop proposal lifecycle services (`S2-3`, `ADR-013`).

mod config;
mod decisions;
mod dispatch_requests;
mod dispatch_service;
mod kind_handlers;
pub mod kind_registry;
mod preview_builders;
mod preview_kinds;
mod preview_service;
mod proposal_dtos;
mod record_service;

pub use config::ProposalServiceConfig;
pub use decisions::ProposalDecisionService;
pub use dispatch_service::ProposalDispatchService;
pub use kind_registry::{
    ProposalKindDecisionContext, ProposalKindHandler, ProposalKindPreviewContext,
    ProposalKindRegistry,
};
pub use preview_builders::{
    DeleteImpactPreviewInfo, DriftSyncPreviewInfo, McpProposalInboxItem, McpProposalPreviewBundle,
    RestoreSnapshotPreviewInfo,
};
pub use preview_service::ProposalPreviewService;
pub use proposal_dtos::*;
pub use record_service::RuntimeRunRecordService;
