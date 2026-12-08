//! Runtime run & human-in-the-loop 5-kind proposal approval lifecycle service (`ADR-013`).
//!
//! Pure core (zero OS, network, or runtime dependencies).

use std::sync::Arc;

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalTokenVerifierPort, AuditLogPort, DocumentRepository,
    DriftIntentRepository, EntropySourcePort, PolicyPort, ProposalRecord, RuntimeRunRecord,
    RuntimeRunRepository, RuntimeRunSyncSummary, VersionRepository, WorkspaceLeaseGuard,
    WorkspaceLeasePort, DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};

use crate::catalog_service::CatalogService;
use crate::drift_sync::DRIFT_SYNC_PROPOSAL_RUN_KIND;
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

    /// Persists a typed `mcp_proposal` with an internally minted HMAC `approval_binding` (`F-R17-08`).
    pub fn create_signed_typed_mcp_proposal(
        &self,
        mut req: CreateTypedMcpProposalRequest,
    ) -> Result<ProposalRecord, ApplicationError> {
        if req.approval_binding.is_none() {
            let nonce = hex::encode(self.entropy.random_nonce_128()?);
            let action = if !req.is_pre_document_draft
                && req.subtype.target_action(true) == "import_overwrite"
            {
                ApprovalAction::ImportOverwrite
            } else {
                ApprovalAction::CommitAiProposal
            };
            let token = WorkspaceDocumentService::issue_signed_action_token(
                &req.proposal_id,
                action,
                req.proposer_actor.clone(),
                &req.document_id,
                req.base_document_revision,
                &req.base_topology_fingerprint,
                req.created_at_epoch_secs,
                req.ttl_secs,
                nonce,
                self.verifier.as_ref(),
            )?;
            req.approval_binding = Some(token);
        }
        self.create_typed_mcp_proposal(req)
    }

    /// Persists a `mcp_restore_request` with an internally minted HMAC `approval_binding` (`F-R17-08`).
    pub fn create_signed_restore_request_proposal(
        &self,
        mut req: CreateRestoreRequestProposal,
        topology_fingerprint: &str,
    ) -> Result<ProposalRecord, ApplicationError> {
        if req.approval_binding.is_none() {
            let nonce = hex::encode(self.entropy.random_nonce_128()?);
            let token = WorkspaceDocumentService::issue_signed_action_token(
                &req.proposal_id,
                ApprovalAction::RestoreVersion,
                req.proposer_actor.clone(),
                &req.document_id,
                req.expected_revision,
                topology_fingerprint,
                req.created_at_epoch_secs,
                req.ttl_secs,
                nonce,
                self.verifier.as_ref(),
            )?;
            req.approval_binding = Some(token);
        }
        self.create_restore_request_proposal(req)
    }

    /// Persists a `mcp_delete_request` with an internally minted HMAC `approval_binding` (`F-R17-08`).
    pub fn create_signed_delete_request_proposal(
        &self,
        mut req: CreateDeleteRequestProposal,
        topology_fingerprint: &str,
    ) -> Result<ProposalRecord, ApplicationError> {
        if req.approval_binding.is_none() {
            let nonce = hex::encode(self.entropy.random_nonce_128()?);
            let bound_id = crate::workspace_service::delete_document_proposal_id(
                &req.document_id,
                req.expected_revision,
            );
            let token = WorkspaceDocumentService::issue_signed_action_token(
                &bound_id,
                ApprovalAction::DeleteDocument,
                req.proposer_actor.clone(),
                &req.document_id,
                req.expected_revision,
                topology_fingerprint,
                req.created_at_epoch_secs,
                req.ttl_secs,
                nonce,
                self.verifier.as_ref(),
            )?;
            req.approval_binding = Some(token);
        }
        self.create_delete_request_proposal(req)
    }

    /// Persists a `drift_sync_proposal` (`diagram_to_iac`) with an internally minted HMAC `approval_binding` (`F-R17-08`).
    #[allow(clippy::too_many_arguments)]
    pub fn create_signed_diagram_to_iac_proposal(
        &self,
        proposal_id: String,
        document_id: &str,
        document_revision: u64,
        topology_fingerprint: &str,
        actor: &ApprovalActor,
        source_rel_path: &str,
        source_kind: &str,
        source_fingerprint: &str,
        proposed_hcl_preview: &str,
        now_epoch_secs: u64,
        ttl_secs: u64,
    ) -> Result<RuntimeRunRecord, ApplicationError> {
        let nonce = hex::encode(self.entropy.random_nonce_128()?);
        let ttl = ttl_secs.clamp(60, 86_400);
        let token = WorkspaceDocumentService::issue_signed_action_token(
            &proposal_id,
            ApprovalAction::DriftSyncApply,
            actor.clone(),
            document_id,
            document_revision,
            topology_fingerprint,
            now_epoch_secs,
            ttl,
            nonce,
            self.verifier.as_ref(),
        )?;
        let exp = now_epoch_secs.saturating_add(ttl);
        let record = RuntimeRunRecord {
            run_id: proposal_id,
            document_id: document_id.to_string(),
            kind: DRIFT_SYNC_PROPOSAL_RUN_KIND.to_string(),
            document_revision,
            fingerprint: topology_fingerprint.to_string(),
            engine_version: "p2a-drift/2".to_string(),
            status: "pending_approval".to_string(),
            artifact: serde_json::json!({
                "schema_version": 2,
                "proposer_actor": actor.audit_label(),
                "source_rel_path": source_rel_path,
                "source_kind": source_kind,
                "source_fingerprint": source_fingerprint,
                "direction": "diagram_to_iac",
                "target_rel_path": source_rel_path,
                "diagram_to_iac_hcl": proposed_hcl_preview,
                "approval_binding": token,
            }),
            created_at_epoch_secs: now_epoch_secs,
            expires_at_epoch_secs: Some(exp),
        };
        self.save_run(&record)?;
        Ok(record)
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
