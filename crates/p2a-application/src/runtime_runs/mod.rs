//! Cohesive runtime run & 5-kind human-in-the-loop proposal lifecycle services (`S2-3`, `ADR-013`).

mod config;
mod decision_service;
mod decisions;
mod dispatch_requests;
mod dispatch_service;
pub(crate) mod drift_sync;
mod handoff_helpers;
mod kind_handlers;
pub mod kind_registry;
mod preview_kinds;
mod preview_service;
mod proposal_dtos;
mod record_service;
mod token_helpers;

pub use config::ProposalServiceConfig;
pub use decision_service::ProposalDecisionService;
pub use dispatch_service::ProposalDispatchService;
pub use kind_handlers::{build_builtin_proposal_kind_registry, default_proposal_kind_registry};
pub use kind_registry::{
    ProposalKindDecisionContext, ProposalKindHandler, ProposalKindPreviewContext,
    ProposalKindRegistry,
};
pub use preview_service::ProposalPreviewService;
pub use proposal_dtos::*;
pub use record_service::{
    record_deduped_review_run, RecordReviewRunRequest, RuntimeRunRecordService,
};
