//! Declarative Open/Closed `ProposalKindHandler` trait & registry (`S3-4`, `ADR-024`).
//!
//! Collapses all scattered `match kind.as_str()` dispatch across inbox summaries,
//! visual previews, human-in-the-loop CAS decisions, and create-only/commit checks.

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_ports::{
    ApprovalActor, DocumentReadPort, ProposalRecord, VersionSnapshotPort, WorkspaceIacReader,
    WorkspaceIacWriter, WorkspaceLeaseGuard,
};
use serde_json::Value;

use super::config::ProposalServiceConfig;
use super::proposal_dtos::{
    McpProposalDecision, McpProposalDecisionOutcome, McpProposalPreviewBundle,
};
use super::token_helpers::DecisionMeta;
use crate::catalog_service::CatalogService;
use crate::workspace_service::DocumentLifecycleService;
use crate::ApplicationError;

/// Shared context passed into [`ProposalKindHandler::build_preview`].
pub struct ProposalKindPreviewContext<'a> {
    pub run: ProposalRecord,
    pub status: String,
    pub actor: Option<String>,
    pub diff: Value,
    pub proposal_subtype: Option<String>,
    pub doc_reads: &'a dyn DocumentReadPort,
    pub versions: &'a dyn VersionSnapshotPort,
    pub catalog: &'a CatalogService,
}

/// Shared context passed into [`ProposalKindHandler::decide`].
pub struct ProposalKindDecisionContext<'a, 'b> {
    pub config: &'a ProposalServiceConfig,
    pub lifecycle: &'a DocumentLifecycleService<'a>,
    pub run: &'b ProposalRecord,
    pub reviewer_actor: &'b ApprovalActor,
    pub now_epoch_secs: u64,
    pub expected_doc_rev: Option<u64>,
    pub decision: McpProposalDecision,
    pub lease: Option<&'b WorkspaceLeaseGuard>,
    pub workspace_iac: Option<(&'b dyn WorkspaceIacReader, &'b dyn WorkspaceIacWriter)>,
}

impl<'a, 'b> ProposalKindDecisionContext<'a, 'b> {
    pub(super) fn decision_meta(&self) -> DecisionMeta<'b> {
        DecisionMeta {
            document_id: &self.run.target_document_id,
            proposal_id: &self.run.run_id,
            reviewer_actor: self.reviewer_actor,
            now_epoch_secs: self.now_epoch_secs,
        }
    }
}

impl std::fmt::Debug for ProposalKindPreviewContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProposalKindPreviewContext")
            .field("proposal_id", &self.run.run_id)
            .field("kind", &self.run.kind)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ProposalKindDecisionContext<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProposalKindDecisionContext")
            .field("proposal_id", &self.run.run_id)
            .field("kind", &self.run.kind)
            .field("expected_doc_rev", &self.expected_doc_rev)
            .finish_non_exhaustive()
    }
}

/// Open/Closed handler encapsulating per-kind summary formatting, preview building,
/// approval CAS decision execution, and commit/create-only guards (`S3-4`).
pub trait ProposalKindHandler: Send + Sync {
    fn kind_id(&self) -> &'static str;

    fn preview_kind(&self) -> &'static str;

    fn default_summary(&self, rec: &ProposalRecord) -> String;

    fn build_preview(
        &self,
        ctx: ProposalKindPreviewContext<'_>,
    ) -> Result<McpProposalPreviewBundle, ApplicationError>;

    fn decide(
        &self,
        ctx: ProposalKindDecisionContext<'_, '_>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError>;

    fn supports_create_only_at_rev_zero(&self) -> bool {
        false
    }

    fn supports_human_approved_doc_commit(&self) -> bool {
        false
    }

    fn supports_human_approved_restore_exec(&self) -> bool {
        false
    }
}

/// Thread-safe registry of [`ProposalKindHandler`] implementations (`S3-4`).
#[derive(Clone, Default)]
pub struct ProposalKindRegistry {
    handlers: BTreeMap<String, Arc<dyn ProposalKindHandler>>,
    order: Vec<String>,
}

impl std::fmt::Debug for ProposalKindRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProposalKindRegistry")
            .field("kinds", &self.order)
            .finish()
    }
}

impl ProposalKindRegistry {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Registers (or replaces) a [`ProposalKindHandler`], preserving deterministic registration order.
    pub fn register(&mut self, handler: Arc<dyn ProposalKindHandler>) -> &mut Self {
        let key = handler.kind_id().to_string();
        if !self.handlers.contains_key(&key) {
            self.order.push(key.clone());
        }
        self.handlers.insert(key, handler);
        self
    }

    pub fn get(&self, kind: &str) -> Option<&dyn ProposalKindHandler> {
        self.handlers.get(kind).map(Arc::as_ref)
    }

    pub fn registered_kinds(&self) -> Vec<String> {
        self.order.clone()
    }
}
