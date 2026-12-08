//! Runtime run & human-in-the-loop 5-kind proposal approval lifecycle service (`ADR-013`).
//!
//! Pure core (zero OS, network, or runtime dependencies).

use std::sync::Arc;

use p2a_ports::{
    ApprovalTokenVerifierPort, AuditLogPort, DocumentRepository, DriftIntentRepository,
    EntropySourcePort, PolicyPort, RuntimeRunRecord, RuntimeRunRepository, RuntimeRunSyncSummary,
    VersionRepository, WorkspaceLeaseGuard, WorkspaceLeasePort, DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};

use crate::catalog_service::CatalogService;
pub use crate::runtime_run_preview::{
    DeleteImpactPreviewInfo, DriftSyncPreviewInfo, McpProposalInboxItem, McpProposalPreviewBundle,
    RestoreSnapshotPreviewInfo,
};
use crate::runtime_run_types::compute_effective_status;
pub use crate::runtime_run_types::{
    CommitHumanApprovedProposalRequest, CreateDeleteRequestProposal, CreateRestoreRequestProposal,
    CreateTypedMcpProposalRequest, DecideMcpProposalRequest, DecideProposalCasRequest,
    McpProposalAppliedOutcome, McpProposalCommittedOutcome, McpProposalDecision,
    McpProposalDecisionOutcome, ProposalInspectionSummary, ProposalSubtype, ALL_PROPOSAL_KINDS,
    MCP_DELETE_REQUEST_RUN_KIND, MCP_PROPOSAL_RUN_KIND, MCP_RESTORE_REQUEST_RUN_KIND,
};
use crate::workspace_service::WorkspaceDocumentService;
use crate::ApplicationError;

/// Application service owning `RuntimeRunRepository` and the unified 5-kind approval lifecycle.
pub struct RuntimeRunService {
    pub(crate) runs: Arc<dyn RuntimeRunRepository>,
    pub(crate) docs: Arc<dyn DocumentRepository>,
    pub(crate) versions: Arc<dyn VersionRepository>,
    pub(crate) audit: Arc<dyn AuditLogPort>,
    pub(crate) policy: Arc<dyn PolicyPort>,
    pub(crate) verifier: Arc<dyn ApprovalTokenVerifierPort>,
    pub(crate) catalog: Arc<CatalogService>,
    pub(crate) entropy: Arc<dyn EntropySourcePort>,
    pub(crate) drift_intents: Option<Arc<dyn DriftIntentRepository>>,
    pub(crate) workspace_lease: Option<Arc<dyn WorkspaceLeasePort>>,
}

impl std::fmt::Debug for RuntimeRunService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeRunService").finish()
    }
}

impl RuntimeRunService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        runs: Arc<dyn RuntimeRunRepository>,
        docs: Arc<dyn DocumentRepository>,
        versions: Arc<dyn VersionRepository>,
        audit: Arc<dyn AuditLogPort>,
        policy: Arc<dyn PolicyPort>,
        verifier: Arc<dyn ApprovalTokenVerifierPort>,
        catalog: Arc<CatalogService>,
        entropy: Arc<dyn EntropySourcePort>,
    ) -> Self {
        Self {
            runs,
            docs,
            versions,
            audit,
            policy,
            verifier,
            catalog,
            entropy,
            drift_intents: None,
            workspace_lease: None,
        }
    }

    pub fn with_drift_intents(mut self, drift_intents: Arc<dyn DriftIntentRepository>) -> Self {
        self.drift_intents = Some(drift_intents);
        self
    }

    pub fn with_workspace_lease(mut self, lease: Arc<dyn WorkspaceLeasePort>) -> Self {
        self.workspace_lease = Some(lease);
        self
    }

    pub(crate) fn acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<WorkspaceLeaseGuard>, ApplicationError> {
        match self.workspace_lease.as_deref() {
            Some(lease) => lease
                .try_acquire_write_lease(owner, now_epoch_secs, DEFAULT_WORKSPACE_LEASE_TTL_SECS)
                .map(Some)
                .map_err(ApplicationError::Port),
            None => Ok(None),
        }
    }

    pub fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, ApplicationError> {
        self.runs
            .list_runs(document_id, kind, limit)
            .map_err(ApplicationError::Port)
    }

    pub fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, ApplicationError> {
        self.runs.get_run(run_id).map_err(ApplicationError::Port)
    }

    pub fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), ApplicationError> {
        let _lease = self.acquire_write_lease("runtime_run", run.created_at_epoch_secs)?;
        self.runs.save_run(run).map_err(ApplicationError::Port)
    }

    pub fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, ApplicationError> {
        let _lease = self.acquire_write_lease("runtime_run_purge", now_epoch_secs)?;
        self.runs
            .purge_expired_runs(now_epoch_secs)
            .map_err(ApplicationError::Port)
    }

    pub fn list_run_sync_summaries(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, ApplicationError> {
        self.runs
            .list_run_sync_summaries(kind, limit)
            .map_err(ApplicationError::Port)
    }

    pub fn list_mcp_proposals_inbox(
        &self,
        document_id: &str,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<McpProposalInboxItem>, ApplicationError> {
        self.list_mcp_proposals_inbox_workspace(Some(document_id), now_epoch_secs, limit)
    }

    pub fn preview_mcp_proposal(
        &self,
        document_id: &str,
        proposal_id: &str,
        now_epoch_secs: u64,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        self.preview_mcp_proposal_workspace(Some(document_id), proposal_id, now_epoch_secs)
    }

    /// Read-only list of non-expired `pending_approval` `mcp_proposal` runs (never mutates DB).
    pub fn list_pending_mcp_proposals(
        &self,
        document_id: &str,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, ApplicationError> {
        let runs = self
            .runs
            .list_runs(document_id, Some(MCP_PROPOSAL_RUN_KIND), limit)?;
        Ok(runs
            .into_iter()
            .filter(|r| {
                compute_effective_status(&r.status, r.expires_at_epoch_secs, now_epoch_secs)
                    == "pending_approval"
            })
            .collect())
    }

    pub(crate) fn workspace(&self) -> WorkspaceDocumentService<'_> {
        let (d, v, a, p, e) = (
            &self.docs,
            &self.versions,
            &self.audit,
            &self.policy,
            &self.entropy,
        );
        WorkspaceDocumentService::new(d.as_ref(), v.as_ref(), a.as_ref(), p.as_ref(), e.as_ref())
    }
}
