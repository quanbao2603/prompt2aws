//! Built-in 5-kind [`ProposalKindHandler`] implementations and process-wide registry (`S3-4`, `ADR-013`).

use std::sync::{Arc, OnceLock};

use p2a_ports::ProposalRecord;

use super::decisions::{
    decide_delete_kind, decide_doc_candidate_kind, decide_drift_kind, decide_restore_kind,
    DecisionExecutionContext,
};
use super::handoff_helpers::extract_patch_summary;
use super::kind_registry::{
    ProposalKindDecisionContext, ProposalKindHandler, ProposalKindPreviewContext,
    ProposalKindRegistry,
};
use super::preview_kinds::{
    build_delete_preview, build_drift_preview, build_restore_preview,
    build_topology_candidate_preview,
};
use super::proposal_dtos::{
    McpProposalDecisionOutcome, McpProposalPreviewBundle, MCP_DELETE_REQUEST_RUN_KIND,
    MCP_PROPOSAL_RUN_KIND, MCP_RESTORE_REQUEST_RUN_KIND,
};
use crate::ai_service::LONG_SPEC_PREVIEW_RUN_KIND;
use crate::runtime_runs::drift_sync::DRIFT_SYNC_PROPOSAL_RUN_KIND;
use crate::ApplicationError;

/// Returns the shared process-wide registry seeded with all 5 canonical proposal kinds.
pub fn default_proposal_kind_registry() -> &'static ProposalKindRegistry {
    static REGISTRY: OnceLock<ProposalKindRegistry> = OnceLock::new();
    REGISTRY.get_or_init(build_builtin_proposal_kind_registry)
}

/// Constructs a fresh registry pre-populated with all 5 canonical proposal handlers.
pub fn build_builtin_proposal_kind_registry() -> ProposalKindRegistry {
    let mut reg = ProposalKindRegistry::empty();
    reg.register(Arc::new(McpProposalKindHandler))
        .register(Arc::new(LongSpecPreviewKindHandler))
        .register(Arc::new(RestoreRequestKindHandler))
        .register(Arc::new(DeleteRequestKindHandler))
        .register(Arc::new(DriftSyncKindHandler));
    reg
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
        decide_doc_candidate_kind(
            ctx.config,
            ctx.lifecycle,
            ctx.run,
            &meta,
            ctx.expected_doc_rev,
            ctx.decision,
            self.supports_create_only_at_rev_zero(),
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
        decide_doc_candidate_kind(
            ctx.config,
            ctx.lifecycle,
            ctx.run,
            &meta,
            ctx.expected_doc_rev,
            ctx.decision,
            self.supports_create_only_at_rev_zero(),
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
        decide_restore_kind(
            ctx.config,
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
        decide_delete_kind(
            ctx.config,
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
        decide_drift_kind(
            ctx.config,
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

#[cfg(test)]
mod tests {
    use super::super::kind_registry::ProposalKindPreviewContext;
    use super::super::proposal_dtos::ALL_PROPOSAL_KINDS;
    use super::*;

    struct CustomTestKindHandler;

    impl ProposalKindHandler for CustomTestKindHandler {
        fn kind_id(&self) -> &'static str {
            "custom_audit_proposal"
        }

        fn preview_kind(&self) -> &'static str {
            "custom_audit"
        }

        fn default_summary(&self, rec: &ProposalRecord) -> String {
            format!("Custom audit '{}'", rec.run_id)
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
            Ok(McpProposalDecisionOutcome::Rejected {
                proposal_id: ctx.run.run_id.clone(),
            })
        }
    }

    #[test]
    fn default_registry_matches_all_proposal_kinds_and_allows_extension() {
        let reg = default_proposal_kind_registry();
        let kinds = reg.registered_kinds();
        let expected: Vec<String> = ALL_PROPOSAL_KINDS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(kinds, expected);

        for kind in ALL_PROPOSAL_KINDS {
            let h = reg.get(kind);
            assert!(h.is_some(), "missing handler for '{kind}'");
        }

        let mut custom = build_builtin_proposal_kind_registry();
        custom.register(Arc::new(CustomTestKindHandler));
        let registered = custom.get("custom_audit_proposal");
        assert!(registered.is_some());
        assert_eq!(registered.map(|h| h.preview_kind()), Some("custom_audit"));
    }
}
