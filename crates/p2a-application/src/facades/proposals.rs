//! Narrow 5-kind human-in-the-loop proposal workflow & runtime handoff facade (`S2-2`, `S2-4`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalActor, ProposalQueryFilter, ProposalRecord, ProposalSyncSummary,
    ProposalTerminalReceipt, RuntimeRunRecord, RuntimeRunSyncSummary,
    WorkspaceRuntimeDescriptorPort,
};

use crate::runtime_runs::{
    CommitHumanApprovedProposalRequest, CreateDeleteRequestProposal, CreateRestoreRequestProposal,
    CreateSignedDiagramToIacProposalRequest, CreateTypedMcpProposalRequest,
    DecideMcpProposalRequest, DecideProposalCasRequest, McpProposalCommittedOutcome,
    McpProposalDecisionOutcome, McpProposalInboxItem, McpProposalPreviewBundle,
    ProposalDecisionService, ProposalDispatchService, ProposalInspectionSummary,
    ProposalPreviewService, ProposalServiceConfig, RuntimeRunRecordService,
};
use crate::workspace_policy::runtime_descriptor::{
    LoopbackRuntimeDescriptor, RuntimeHandoffService, WebHandoffTarget,
};
use crate::workspace_service::RestoreVersionResult;
use crate::ApplicationError;

/// Narrow inbound port for 5-kind proposal workflow & runtime handoff (`S2-2`).
pub trait ProposalWorkflowPort {
    fn list_mcp_proposals_workspace(
        &self,
        document_id: Option<&str>,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<McpProposalInboxItem>, ApplicationError>;

    fn preview_mcp_proposal_workspace(
        &self,
        document_id: Option<&str>,
        proposal_id: &str,
        now_epoch_secs: u64,
    ) -> Result<McpProposalPreviewBundle, ApplicationError>;

    fn decide_proposal_cas(
        &self,
        req: DecideProposalCasRequest,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError>;

    fn list_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
        now_epoch_secs: u64,
    ) -> Result<(Vec<ProposalInspectionSummary>, Option<String>), ApplicationError>;

    fn get_proposal_summary(
        &self,
        run_id: &str,
        document_id: Option<&str>,
        now_epoch_secs: u64,
    ) -> Result<ProposalInspectionSummary, ApplicationError>;

    fn commit_human_approved_proposal(
        &self,
        req: CommitHumanApprovedProposalRequest,
    ) -> Result<McpProposalCommittedOutcome, ApplicationError>;

    fn prepare_web_handoff(
        &self,
        doc_id: Option<&str>,
        page_id: Option<&str>,
        proposal_id: Option<&str>,
    ) -> Result<Option<WebHandoffTarget>, ApplicationError>;
}

/// Cohesive facade delegating to `RuntimeRunRecordService`, `ProposalPreviewService`,
/// `ProposalDispatchService`, `ProposalDecisionService`, and `RuntimeHandoffService` (`S2-2`, `S2-3`).
#[derive(Clone)]
pub struct ProposalWorkflowFacade<'a> {
    pub(crate) runtime: ProposalServiceConfig,
    pub(crate) workspace_iac_reader: &'a dyn p2a_ports::WorkspaceIacReader,
    pub(crate) workspace_iac_writer: &'a dyn p2a_ports::WorkspaceIacWriter,
    pub(crate) runtime_descriptor_store: Option<&'a Arc<dyn WorkspaceRuntimeDescriptorPort>>,
}

impl std::fmt::Debug for ProposalWorkflowFacade<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProposalWorkflowFacade").finish()
    }
}

impl ProposalWorkflowFacade<'_> {
    pub fn records(&self) -> RuntimeRunRecordService {
        RuntimeRunRecordService::from_config(self.runtime.clone())
    }

    pub fn previews(&self) -> ProposalPreviewService {
        ProposalPreviewService::from_config(self.runtime.clone())
    }

    pub fn dispatch(&self) -> ProposalDispatchService {
        ProposalDispatchService::from_config(self.runtime.clone())
    }

    pub fn decisions(&self) -> ProposalDecisionService {
        ProposalDecisionService::from_config(self.runtime.clone())
    }

    pub fn handoff(&self) -> RuntimeHandoffService {
        RuntimeHandoffService::new(self.runtime_descriptor_store.cloned())
    }

    pub fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, ApplicationError> {
        self.records().list_runs(document_id, kind, limit)
    }

    pub fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, ApplicationError> {
        self.records().get_run(run_id)
    }

    pub fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), ApplicationError> {
        self.records().save_run(run)
    }

    pub fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, ApplicationError> {
        self.records().purge_expired_runs(now_epoch_secs)
    }

    pub fn list_run_sync_summaries(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, ApplicationError> {
        self.records().list_run_sync_summaries(kind, limit)
    }

    pub fn get_proposal_record(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalRecord>, ApplicationError> {
        self.records().get_proposal_record(run_id)
    }

    pub fn get_terminal_receipt(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, ApplicationError> {
        self.records().get_terminal_receipt(run_id)
    }

    pub fn list_proposal_sync_summaries_paged(
        &self,
        kinds: &[&str],
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), ApplicationError> {
        self.records()
            .list_proposal_sync_summaries_paged(kinds, cursor, limit)
    }

    pub fn purge_expired_with_retention(
        &self,
        now_epoch_secs: u64,
        retention_secs: u64,
    ) -> Result<usize, ApplicationError> {
        self.records()
            .purge_expired_with_retention(now_epoch_secs, retention_secs)
    }

    pub fn list_mcp_proposals_inbox(
        &self,
        document_id: &str,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<McpProposalInboxItem>, ApplicationError> {
        self.previews()
            .list_mcp_proposals_inbox(document_id, now_epoch_secs, limit)
    }

    pub fn list_mcp_proposals_workspace(
        &self,
        document_id: Option<&str>,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<McpProposalInboxItem>, ApplicationError> {
        self.previews()
            .list_mcp_proposals_inbox_workspace(document_id, now_epoch_secs, limit)
    }

    pub fn preview_mcp_proposal(
        &self,
        document_id: &str,
        proposal_id: &str,
        now_epoch_secs: u64,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        self.previews()
            .preview_mcp_proposal(document_id, proposal_id, now_epoch_secs)
    }

    pub fn preview_mcp_proposal_workspace(
        &self,
        document_id: Option<&str>,
        proposal_id: &str,
        now_epoch_secs: u64,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        self.previews()
            .preview_mcp_proposal_workspace(document_id, proposal_id, now_epoch_secs)
    }

    pub fn list_pending_mcp_proposals(
        &self,
        document_id: &str,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, ApplicationError> {
        self.previews()
            .list_pending_mcp_proposals(document_id, now_epoch_secs, limit)
    }

    pub fn list_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
        now_epoch_secs: u64,
    ) -> Result<(Vec<ProposalInspectionSummary>, Option<String>), ApplicationError> {
        self.previews().list_proposals_paged(filter, now_epoch_secs)
    }

    pub fn get_proposal_summary(
        &self,
        run_id: &str,
        document_id: Option<&str>,
        now_epoch_secs: u64,
    ) -> Result<ProposalInspectionSummary, ApplicationError> {
        self.previews()
            .get_proposal_summary(run_id, document_id, now_epoch_secs)
    }

    pub fn create_typed_mcp_proposal(
        &self,
        req: CreateTypedMcpProposalRequest,
    ) -> Result<ProposalRecord, ApplicationError> {
        self.dispatch().create_typed_mcp_proposal(req)
    }

    pub fn create_signed_typed_mcp_proposal(
        &self,
        req: CreateTypedMcpProposalRequest,
    ) -> Result<ProposalRecord, ApplicationError> {
        self.dispatch().create_signed_typed_mcp_proposal(req)
    }

    pub fn create_restore_request_proposal(
        &self,
        req: CreateRestoreRequestProposal,
    ) -> Result<ProposalRecord, ApplicationError> {
        self.dispatch().create_restore_request_proposal(req)
    }

    pub fn create_signed_restore_request_proposal(
        &self,
        req: CreateRestoreRequestProposal,
        topology_fingerprint: &str,
    ) -> Result<ProposalRecord, ApplicationError> {
        self.dispatch()
            .create_signed_restore_request_proposal(req, topology_fingerprint)
    }

    pub fn create_delete_request_proposal(
        &self,
        req: CreateDeleteRequestProposal,
    ) -> Result<ProposalRecord, ApplicationError> {
        self.dispatch().create_delete_request_proposal(req)
    }

    pub fn create_signed_delete_request_proposal(
        &self,
        req: CreateDeleteRequestProposal,
        topology_fingerprint: &str,
    ) -> Result<ProposalRecord, ApplicationError> {
        self.dispatch()
            .create_signed_delete_request_proposal(req, topology_fingerprint)
    }

    pub fn create_signed_diagram_to_iac_proposal(
        &self,
        req: CreateSignedDiagramToIacProposalRequest<'_>,
    ) -> Result<RuntimeRunRecord, ApplicationError> {
        self.dispatch().create_signed_diagram_to_iac_proposal(req)
    }

    pub fn commit_human_approved_proposal(
        &self,
        req: CommitHumanApprovedProposalRequest,
    ) -> Result<McpProposalCommittedOutcome, ApplicationError> {
        self.dispatch().commit_human_approved_proposal(req)
    }

    pub fn execute_approved_restore_by_proposal(
        &self,
        document_id: &str,
        proposal_id: &str,
        expected_document_revision: u64,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<RestoreVersionResult, ApplicationError> {
        self.dispatch().execute_approved_restore_by_proposal(
            document_id,
            proposal_id,
            expected_document_revision,
            actor,
            now_epoch_secs,
        )
    }

    pub fn committed_proposal_context(
        &self,
        proposal_id: &str,
        document_id: &str,
    ) -> serde_json::Value {
        self.dispatch()
            .committed_proposal_context(proposal_id, document_id)
    }

    pub fn decide_mcp_proposal(
        &self,
        req: DecideMcpProposalRequest,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        self.decisions().decide_mcp_proposal(req)
    }

    pub fn decide_proposal_cas(
        &self,
        req: DecideProposalCasRequest,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        self.decisions().decide_proposal_cas(
            req,
            Some((self.workspace_iac_reader, self.workspace_iac_writer)),
        )
    }

    pub fn read_verified_runtime_descriptor(
        &self,
    ) -> Result<Option<LoopbackRuntimeDescriptor>, ApplicationError> {
        self.handoff().read_verified_descriptor()
    }

    pub fn prepare_web_handoff(
        &self,
        doc_id: Option<&str>,
        page_id: Option<&str>,
        proposal_id: Option<&str>,
    ) -> Result<Option<WebHandoffTarget>, ApplicationError> {
        self.handoff()
            .prepare_web_handoff(doc_id, page_id, proposal_id)
    }

    pub fn record_deduped_review_run(
        &self,
        req: crate::runtime_runs::RecordReviewRunRequest<'_>,
    ) -> Result<(String, bool), ApplicationError> {
        crate::runtime_runs::record_deduped_review_run(&self.records(), req)
    }
}

impl ProposalWorkflowPort for ProposalWorkflowFacade<'_> {
    fn list_mcp_proposals_workspace(
        &self,
        document_id: Option<&str>,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<McpProposalInboxItem>, ApplicationError> {
        Self::list_mcp_proposals_workspace(self, document_id, now_epoch_secs, limit)
    }

    fn preview_mcp_proposal_workspace(
        &self,
        document_id: Option<&str>,
        proposal_id: &str,
        now_epoch_secs: u64,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        Self::preview_mcp_proposal_workspace(self, document_id, proposal_id, now_epoch_secs)
    }

    fn decide_proposal_cas(
        &self,
        req: DecideProposalCasRequest,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        Self::decide_proposal_cas(self, req)
    }

    fn list_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
        now_epoch_secs: u64,
    ) -> Result<(Vec<ProposalInspectionSummary>, Option<String>), ApplicationError> {
        Self::list_proposals_paged(self, filter, now_epoch_secs)
    }

    fn get_proposal_summary(
        &self,
        run_id: &str,
        document_id: Option<&str>,
        now_epoch_secs: u64,
    ) -> Result<ProposalInspectionSummary, ApplicationError> {
        Self::get_proposal_summary(self, run_id, document_id, now_epoch_secs)
    }

    fn commit_human_approved_proposal(
        &self,
        req: CommitHumanApprovedProposalRequest,
    ) -> Result<McpProposalCommittedOutcome, ApplicationError> {
        Self::commit_human_approved_proposal(self, req)
    }

    fn prepare_web_handoff(
        &self,
        doc_id: Option<&str>,
        page_id: Option<&str>,
        proposal_id: Option<&str>,
    ) -> Result<Option<WebHandoffTarget>, ApplicationError> {
        Self::prepare_web_handoff(self, doc_id, page_id, proposal_id)
    }
}
