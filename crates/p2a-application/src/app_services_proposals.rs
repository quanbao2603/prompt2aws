//! Proposal inbox, 5-kind CAS decision, drift sync, and sample/import facades on `AppServices`
//! (split from `app_services.rs` to obey Gate 9 LOC limits).

use p2a_ports::{
    ApprovalActor, ApprovalToken, DocumentSummary, DocumentVersionSummary, ProposalQueryFilter,
};
use p2a_schema::{ArchitectureDocument, ValidationReport};

use crate::app_services::AppServices;
use crate::drift_sync::{
    DriftCompareDirectionalRequest, DriftComparePathOutcome, DriftRecoveryOutcome,
};
use crate::runtime_run_service::{
    DecideProposalCasRequest, McpProposalDecisionOutcome, McpProposalInboxItem,
    McpProposalPreviewBundle, ProposalInspectionSummary,
};
use crate::sample_service::{CreateFromSampleRequest, SampleDocumentOutcome};
use crate::ApplicationError;

impl AppServices {
    /// Lists workspace-wide or document-scoped pending/approved/expired proposals across all 5 kinds.
    pub fn list_mcp_proposals_workspace(
        &self,
        document_id: Option<&str>,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<McpProposalInboxItem>, ApplicationError> {
        self.runtime_runs
            .list_mcp_proposals_inbox_workspace(document_id, now_epoch_secs, limit)
    }

    /// Builds a discriminated visual/impact preview across all 5 proposal kinds.
    pub fn preview_mcp_proposal_workspace(
        &self,
        document_id: Option<&str>,
        proposal_id: &str,
        now_epoch_secs: u64,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        self.runtime_runs
            .preview_mcp_proposal_workspace(document_id, proposal_id, now_epoch_secs)
    }

    /// Executes a unified human decision (`reject`, `mark_approved`, `approve_and_commit`)
    /// across all 5 proposal kinds with `state_revision` CAS and workspace IaC wiring.
    pub fn decide_proposal_cas(
        &self,
        req: DecideProposalCasRequest,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        self.runtime_runs
            .decide_proposal_cas(req, Some(self.workspace_iac.as_ref()))
    }

    /// Keyset-paged whitelisted proposal query across all 5 kinds and optional terminal receipts.
    pub fn list_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
        now_epoch_secs: u64,
    ) -> Result<(Vec<ProposalInspectionSummary>, Option<String>), ApplicationError> {
        self.runtime_runs
            .list_proposals_paged(filter, now_epoch_secs)
    }

    /// Inspects a single proposal by ID with fallback to durable `proposal_terminal_receipts`.
    pub fn get_proposal_summary(
        &self,
        run_id: &str,
        document_id: Option<&str>,
        now_epoch_secs: u64,
    ) -> Result<ProposalInspectionSummary, ApplicationError> {
        self.runtime_runs
            .get_proposal_summary(run_id, document_id, now_epoch_secs)
    }

    /// Direction-bound workspace drift comparison persisting `drift_sync_proposal` (`MCP-5` / `CLI-5`).
    pub fn compare_drift_directional_from_workspace_path(
        &self,
        req: &DriftCompareDirectionalRequest,
    ) -> Result<DriftComparePathOutcome, ApplicationError> {
        self.runtime_runs
            .compare_drift_directional_from_workspace_path(self.workspace_iac.as_ref(), req)
    }

    /// Reconciles incomplete `drift_sync_intents` after crash/DB-busy (`ADR-013`).
    pub fn recover_drift_sync_intents(
        &self,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<DriftRecoveryOutcome, ApplicationError> {
        self.runtime_runs.recover_drift_sync_intents(
            self.workspace_iac.as_ref(),
            now_epoch_secs,
            limit,
        )
    }

    /// Create-only sample instantiation failing with `Conflict` if `document_id` already exists.
    pub fn create_from_sample_create_only(
        &self,
        req: CreateFromSampleRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<SampleDocumentOutcome, ApplicationError> {
        self.samples
            .create_from_sample_create_only(&self.workspace(), req, actor, now_epoch_secs)
    }

    /// Validated create/replace document import without renaming IDs or trusting YAML revisions.
    pub fn import_or_replace_document(
        &self,
        doc: ArchitectureDocument,
        expected_revision: Option<u64>,
        actor: &ApprovalActor,
        summary: &str,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary, ValidationReport), ApplicationError> {
        self.import_or_replace_document_with_approval(
            doc,
            expected_revision,
            actor,
            summary,
            None,
            now_epoch_secs,
        )
    }

    /// Validated create/replace document import accepting an explicit destructive `ApprovalToken`.
    pub fn import_or_replace_document_with_approval(
        &self,
        doc: ArchitectureDocument,
        expected_revision: Option<u64>,
        actor: &ApprovalActor,
        summary: &str,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary, ValidationReport), ApplicationError> {
        self.workspace().import_or_replace_document(
            &self.catalog,
            doc,
            expected_revision,
            actor,
            summary,
            approval_token,
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }
}
