//! Durable `runtime_runs` persistence & atomic commit for multi-page `long_spec_preview` (`B7-C07`, `ADR-013`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalActor, ApprovalTokenVerifierPort, AuditLogPort, DocumentReadPort,
    DocumentVersionSummary, DocumentWritePort, EntropySourcePort, HistoryCursorPort, PolicyPort,
    ProposalLifecyclePort, ProposalRecord, VersionSnapshotPort, WorkspaceLeaseGuard,
    WorkspaceLeasePort, DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};
use p2a_security_core::ApprovalTokenGuard;

use super::proposal_commit::ProposalCommitService;
use crate::ai_service::{
    AiArchitectureService, AiProposalPreview, CommitProposalRequest, CommitProposalResult,
    LONG_SPEC_PREVIEW_RUN_KIND,
};
use crate::catalog_service::CatalogService;
use crate::workspace_policy::audit_trail::AuditSequenceCounter;
use crate::workspace_service::DocumentLifecycleService;
use crate::ApplicationError;

/// Borrowed configuration bundle for constructing [`AiLongSpecRunCoordinator`].
#[derive(Clone)]
pub struct AiLongSpecRunConfig<'a> {
    pub proposal_lifecycle: &'a dyn ProposalLifecyclePort,
    pub doc_reads: &'a dyn DocumentReadPort,
    pub doc_writes: &'a dyn DocumentWritePort,
    pub history_cursor: &'a dyn HistoryCursorPort,
    pub versions: &'a dyn VersionSnapshotPort,
    pub audit: &'a dyn AuditLogPort,
    pub policy: &'a dyn PolicyPort,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub catalog: &'a Arc<CatalogService>,
    pub entropy: &'a dyn EntropySourcePort,
    pub audit_seq: &'a Arc<AuditSequenceCounter>,
    pub workspace_lease: Option<&'a dyn WorkspaceLeasePort>,
}

impl std::fmt::Debug for AiLongSpecRunConfig<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiLongSpecRunConfig").finish()
    }
}

/// Dedicated application coordinator owning multi-page `long_spec_preview` persistence and
/// atomic CAS commits (`B7-C07`, `ADR-013`, `S2-3`).
#[derive(Clone)]
pub struct AiLongSpecRunCoordinator<'a> {
    pub(crate) proposal_lifecycle: &'a dyn ProposalLifecyclePort,
    pub(crate) doc_reads: &'a dyn DocumentReadPort,
    pub(crate) doc_writes: &'a dyn DocumentWritePort,
    pub(crate) history_cursor: &'a dyn HistoryCursorPort,
    pub(crate) versions: &'a dyn VersionSnapshotPort,
    pub(crate) audit: &'a dyn AuditLogPort,
    pub(crate) policy: &'a dyn PolicyPort,
    pub(crate) verifier: &'a dyn ApprovalTokenVerifierPort,
    pub(crate) catalog: &'a Arc<CatalogService>,
    pub(crate) entropy: &'a dyn EntropySourcePort,
    pub(crate) audit_seq: &'a Arc<AuditSequenceCounter>,
    pub(crate) workspace_lease: Option<&'a dyn WorkspaceLeasePort>,
}

impl<'a> std::fmt::Debug for AiLongSpecRunCoordinator<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiLongSpecRunCoordinator").finish()
    }
}

impl<'a> AiLongSpecRunCoordinator<'a> {
    pub fn from_config(config: AiLongSpecRunConfig<'a>) -> Self {
        Self {
            proposal_lifecycle: config.proposal_lifecycle,
            doc_reads: config.doc_reads,
            doc_writes: config.doc_writes,
            history_cursor: config.history_cursor,
            versions: config.versions,
            audit: config.audit,
            policy: config.policy,
            verifier: config.verifier,
            catalog: config.catalog,
            entropy: config.entropy,
            audit_seq: config.audit_seq,
            workspace_lease: config.workspace_lease,
        }
    }

    fn acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<WorkspaceLeaseGuard>, ApplicationError> {
        match self.workspace_lease {
            Some(lease) => lease
                .try_acquire_write_lease(owner, now_epoch_secs, DEFAULT_WORKSPACE_LEASE_TTL_SECS)
                .map(Some)
                .map_err(ApplicationError::Port),
            None => Ok(None),
        }
    }
    /// Persists a multi-page preview into `runtime_runs` (`kind = "long_spec_preview"`, 15m TTL).
    pub fn save_long_spec_preview(
        &self,
        preview: &AiProposalPreview,
    ) -> Result<(), ApplicationError> {
        self.save_long_spec_preview_with_actor(preview, None)
    }

    /// Persists a multi-page preview with explicit proposer actor attribution (`MCP-1` / `ADR-013`).
    pub fn save_long_spec_preview_with_actor(
        &self,
        preview: &AiProposalPreview,
        proposer_actor: Option<&ApprovalActor>,
    ) -> Result<(), ApplicationError> {
        let lease_owner = proposer_actor
            .map(ApprovalActor::audit_label)
            .unwrap_or_else(|| "long_spec_preview".to_string());
        let _lease =
            self.acquire_write_lease(&lease_owner, preview.provenance.created_at_epoch_secs)?;
        let mut artifact = serde_json::json!({ "preview": preview });
        if let (Some(actor), Some(obj)) = (proposer_actor, artifact.as_object_mut()) {
            obj.insert(
                "proposer_actor".to_string(),
                serde_json::Value::String(actor.audit_label()),
            );
        }
        let doc_exists = self
            .doc_reads
            .get_document(&preview.provenance.document_id)
            .ok()
            .flatten()
            .is_some();
        let is_pre_document_draft = !doc_exists && preview.provenance.base_document_revision == 0;
        let engine_version = preview
            .long_spec_provenance
            .as_ref()
            .map(|p| p.prompt_contract_version.clone())
            .unwrap_or_else(|| "p2a-long-spec/1".to_string());

        let record = ProposalRecord {
            run_id: preview.provenance.proposal_id.clone(),
            target_document_id: preview.provenance.document_id.clone(),
            document_id: if is_pre_document_draft {
                None
            } else {
                Some(preview.provenance.document_id.clone())
            },
            is_pre_document_draft,
            kind: LONG_SPEC_PREVIEW_RUN_KIND.to_string(),
            document_revision: preview.provenance.base_document_revision,
            fingerprint: preview.provenance.base_topology_fingerprint.clone(),
            engine_version,
            status: "pending_approval".to_string(),
            state_revision: 0,
            artifact,
            created_at_epoch_secs: preview.provenance.created_at_epoch_secs,
            expires_at_epoch_secs: Some(preview.provenance.expires_at_epoch_secs),
            updated_at_epoch_secs: None,
        };
        self.proposal_lifecycle
            .save_proposal(&record)
            .map_err(ApplicationError::Port)
    }

    /// Reloads a pending `long_spec_preview` from `runtime_runs`, rejecting expired/finalized runs.
    pub fn load_long_spec_preview(
        &self,
        proposal_id: &str,
        document_id: &str,
        now_epoch_secs: u64,
    ) -> Result<AiProposalPreview, ApplicationError> {
        let (preview, _is_draft, _state_rev) =
            self.load_long_spec_preview_with_meta(proposal_id, document_id, now_epoch_secs)?;
        Ok(preview)
    }

    fn load_long_spec_preview_with_meta(
        &self,
        proposal_id: &str,
        document_id: &str,
        now_epoch_secs: u64,
    ) -> Result<(AiProposalPreview, bool, u64), ApplicationError> {
        let rec = self
            .proposal_lifecycle
            .get_proposal(proposal_id)?
            .ok_or_else(|| ApplicationError::NotFound {
                code: "PROPOSAL_NOT_FOUND",
                message: format!("long-spec proposal '{proposal_id}' not found"),
            })?;
        let (kind, target_doc_id, status, expires_at, artifact, is_draft, state_rev) = (
            rec.kind,
            rec.target_document_id,
            rec.status,
            rec.expires_at_epoch_secs,
            rec.artifact,
            rec.is_pre_document_draft,
            rec.state_revision,
        );

        if kind != LONG_SPEC_PREVIEW_RUN_KIND || target_doc_id != document_id {
            return Err(ApplicationError::NotFound {
                code: "PROPOSAL_NOT_FOUND",
                message: format!("long-spec proposal '{proposal_id}' does not belong to document"),
            });
        }
        if status != "pending_approval" {
            return Err(ApplicationError::Conflict {
                code: "PROPOSAL_ALREADY_DECIDED",
                message: format!("long-spec proposal already finalized (status='{status}')"),
            });
        }
        if expires_at.is_some_and(|exp| now_epoch_secs >= exp) {
            return Err(ApplicationError::InvalidInput {
                code: "PROPOSAL_EXPIRED",
                message: "long-spec proposal expired".to_string(),
            });
        }
        let raw_preview =
            artifact
                .get("preview")
                .cloned()
                .ok_or_else(|| ApplicationError::InvalidInput {
                    code: "CORRUPT_PROPOSAL",
                    message: "missing preview payload in persisted long_spec_preview run"
                        .to_string(),
                })?;
        let preview =
            serde_json::from_value(raw_preview).map_err(|e| ApplicationError::InvalidInput {
                code: "CORRUPT_PROPOSAL",
                message: format!("corrupt persisted long_spec_preview payload: {e}"),
            })?;
        Ok((preview, is_draft, state_rev))
    }

    /// Atomically commits a persisted `long_spec_preview` (`pending_approval -> committed`) via CAS.
    pub fn commit_long_spec_preview(
        &self,
        document_id: &str,
        proposal_id: &str,
        req: &CommitProposalRequest,
    ) -> Result<(CommitProposalResult, DocumentVersionSummary), ApplicationError> {
        let lease = self.acquire_write_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        let (preview, is_draft, state_rev) =
            self.load_long_spec_preview_with_meta(proposal_id, document_id, req.now_epoch_secs)?;
        if is_draft && self.doc_reads.get_document(document_id)?.is_some() {
            return Err(ApplicationError::Conflict {
                code: "DOC_ALREADY_EXISTS",
                message: format!(
                    "cannot commit pre-document starter proposal '{proposal_id}': document '{document_id}' already exists"
                ),
            });
        }
        let snap = self.catalog.snapshot();
        let ai_svc = AiArchitectureService::new(&snap, self.policy);
        let lifecycle = DocumentLifecycleService::new(
            self.doc_reads,
            self.doc_writes,
            self.history_cursor,
            self.versions,
            self.audit,
            self.policy,
            self.entropy,
        )
        .with_audit_counter(Arc::clone(self.audit_seq));
        ProposalCommitService::new(lifecycle).commit_approved_proposal_with_run_cas_inner(
            crate::workspace_service::CommitApprovedProposalRequest {
                ai_service: &ai_svc,
                document_id,
                preview: &preview,
                expected_revision: req.expected_document_revision,
                expected_topology_fingerprint: req.expected_topology_fingerprint.clone(),
                actor: req.actor.clone(),
                approval_token: req.approval_token.clone(),
                verifier: self.verifier,
                now_epoch_secs: req.now_epoch_secs,
            },
            Some(p2a_ports::RunCasSpec {
                run_id: proposal_id,
                expected_status: "pending_approval",
                expected_state_revision: state_rev,
                new_status: "committed",
                now_epoch_secs: req.now_epoch_secs,
                terminal_receipt: None,
            }),
            lease.as_ref(),
        )
    }
}

#[allow(dead_code)]
fn _assert_verifier_trait_object_safe(_g: &ApprovalTokenGuard) {}
