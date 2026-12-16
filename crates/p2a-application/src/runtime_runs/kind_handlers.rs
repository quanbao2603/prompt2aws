//! Built-in 5-kind [`ProposalKindHandler`] implementations (`S3-4`, `ADR-013`).

use std::sync::Arc;

use p2a_ports::ProposalRecord;

use super::decisions::decision_service::DecisionExecutionContext;
use super::decisions::extract_patch_summary;
use super::kind_registry::{
    ProposalKindDecisionContext, ProposalKindHandler, ProposalKindPreviewContext,
    ProposalKindRegistry,
};
use super::preview_builders::{build_topology_candidate_preview, McpProposalPreviewBundle};
use super::preview_kinds::{build_delete_preview, build_drift_preview, build_restore_preview};
use super::proposal_dtos::{
    McpProposalDecisionOutcome, MCP_DELETE_REQUEST_RUN_KIND, MCP_PROPOSAL_RUN_KIND,
    MCP_RESTORE_REQUEST_RUN_KIND,
};
use crate::ai_service::LONG_SPEC_PREVIEW_RUN_KIND;
use crate::drift_sync::DRIFT_SYNC_PROPOSAL_RUN_KIND;
use crate::ApplicationError;

pub(super) fn register_builtin_handlers(reg: &mut ProposalKindRegistry) {
    reg.register(Arc::new(McpProposalKindHandler))
        .register(Arc::new(LongSpecPreviewKindHandler))
        .register(Arc::new(RestoreRequestKindHandler))
        .register(Arc::new(DeleteRequestKindHandler))
        .register(Arc::new(DriftSyncKindHandler));
}

fn doc_candidate_summary(rec: &ProposalRecord) -> String {
    extract_patch_summary(&rec.artifact, &format!("Proposal {}", rec.run_id))
}

struct McpProposalKindHandler;

impl ProposalKindHandler for McpProposalKindHandler {
    fn kind_id(&self) -> &'static str {
        MCP_PROPOSAL_RUN_KIND
    }

    fn preview_kind(&self) -> &'static str {
        "topology_candidate"
    }

    fn default_summary(&self, rec: &ProposalRecord) -> String {
        doc_candidate_summary(rec)
    }

    fn build_preview(
        &self,
        ctx: ProposalKindPreviewContext<'_>,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        build_topology_candidate_preview(
            ctx.run,
            ctx.status,
            ctx.actor,
            ctx.diff,
            ctx.proposal_subtype,
            ctx.catalog,
        )
    }

    fn decide(
        &self,
        ctx: ProposalKindDecisionContext<'_, '_>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let meta = ctx.decision_meta();
        ctx.decision_service.decide_doc_candidate_kind(
            ctx.lifecycle,
            ctx.run,
            &meta,
            ctx.expected_doc_rev,
            ctx.decision,
        )
    }

    fn supports_human_approved_doc_commit(&self) -> bool {
        true
    }
}

struct LongSpecPreviewKindHandler;

impl ProposalKindHandler for LongSpecPreviewKindHandler {
    fn kind_id(&self) -> &'static str {
        LONG_SPEC_PREVIEW_RUN_KIND
    }

    fn preview_kind(&self) -> &'static str {
        "topology_candidate"
    }

    fn default_summary(&self, rec: &ProposalRecord) -> String {
        doc_candidate_summary(rec)
    }

    fn build_preview(
        &self,
        ctx: ProposalKindPreviewContext<'_>,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        build_topology_candidate_preview(
            ctx.run,
            ctx.status,
            ctx.actor,
            ctx.diff,
            ctx.proposal_subtype,
            ctx.catalog,
        )
    }

    fn decide(
        &self,
        ctx: ProposalKindDecisionContext<'_, '_>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let meta = ctx.decision_meta();
        ctx.decision_service.decide_doc_candidate_kind(
            ctx.lifecycle,
            ctx.run,
            &meta,
            ctx.expected_doc_rev,
            ctx.decision,
        )
    }

    fn supports_create_only_at_rev_zero(&self) -> bool {
        true
    }

    fn supports_human_approved_doc_commit(&self) -> bool {
        true
    }
}

struct RestoreRequestKindHandler;

impl ProposalKindHandler for RestoreRequestKindHandler {
    fn kind_id(&self) -> &'static str {
        MCP_RESTORE_REQUEST_RUN_KIND
    }

    fn preview_kind(&self) -> &'static str {
        "restore_snapshot"
    }

    fn default_summary(&self, rec: &ProposalRecord) -> String {
        let vid = rec
            .artifact
            .get("version_id")
            .and_then(|v| v.as_str())
            .unwrap_or("?");
        format!("Restore snapshot '{vid}'")
    }

    fn build_preview(
        &self,
        ctx: ProposalKindPreviewContext<'_>,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        build_restore_preview(
            ctx.run,
            ctx.status,
            ctx.actor,
            ctx.diff,
            ctx.doc_reads,
            ctx.versions,
            ctx.catalog,
        )
    }

    fn decide(
        &self,
        ctx: ProposalKindDecisionContext<'_, '_>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let meta = ctx.decision_meta();
        ctx.decision_service.decide_restore_kind(
            ctx.lifecycle,
            DecisionExecutionContext {
                run: ctx.run,
                meta: &meta,
                expected_doc_rev: ctx.expected_doc_rev,
                decision: ctx.decision,
                lease: ctx.lease,
            },
        )
    }

    fn supports_human_approved_restore_exec(&self) -> bool {
        true
    }
}

struct DeleteRequestKindHandler;

impl ProposalKindHandler for DeleteRequestKindHandler {
    fn kind_id(&self) -> &'static str {
        MCP_DELETE_REQUEST_RUN_KIND
    }

    fn preview_kind(&self) -> &'static str {
        "delete_impact"
    }

    fn default_summary(&self, rec: &ProposalRecord) -> String {
        format!(
            "Delete document '{}' (rev {})",
            rec.target_document_id, rec.document_revision
        )
    }

    fn build_preview(
        &self,
        ctx: ProposalKindPreviewContext<'_>,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        Ok(build_delete_preview(
            ctx.run, ctx.status, ctx.actor, ctx.diff,
        ))
    }

    fn decide(
        &self,
        ctx: ProposalKindDecisionContext<'_, '_>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let meta = ctx.decision_meta();
        ctx.decision_service.decide_delete_kind(
            ctx.lifecycle,
            DecisionExecutionContext {
                run: ctx.run,
                meta: &meta,
                expected_doc_rev: ctx.expected_doc_rev,
                decision: ctx.decision,
                lease: ctx.lease,
            },
        )
    }
}

struct DriftSyncKindHandler;

impl ProposalKindHandler for DriftSyncKindHandler {
    fn kind_id(&self) -> &'static str {
        DRIFT_SYNC_PROPOSAL_RUN_KIND
    }

    fn preview_kind(&self) -> &'static str {
        "drift_sync"
    }

    fn default_summary(&self, rec: &ProposalRecord) -> String {
        let src = rec
            .artifact
            .get("source_rel_path")
            .and_then(|v| v.as_str())
            .unwrap_or("workspace");
        let dir = rec
            .artifact
            .get("direction")
            .and_then(|v| v.as_str())
            .unwrap_or("both");
        format!("Drift sync ({dir}) against '{src}'")
    }

    fn build_preview(
        &self,
        ctx: ProposalKindPreviewContext<'_>,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        build_drift_preview(
            ctx.run,
            ctx.status,
            ctx.actor,
            ctx.diff,
            ctx.doc_reads,
            ctx.catalog,
        )
    }

    fn decide(
        &self,
        ctx: ProposalKindDecisionContext<'_, '_>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let meta = ctx.decision_meta();
        ctx.decision_service.decide_drift_kind(
            DecisionExecutionContext {
                run: ctx.run,
                meta: &meta,
                expected_doc_rev: ctx.expected_doc_rev,
                decision: ctx.decision,
                lease: ctx.lease,
            },
            ctx.workspace_iac,
        )
    }
}
