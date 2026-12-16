//! Narrow version-history and Undo/Redo domain facade + inbound port trait (`S2-2`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, AuditLogPort,
    DocumentReadPort, DocumentVersionSummary, DocumentWritePort, EntropySourcePort,
    HistoryCursorPort, PolicyPort, PortError, VersionSnapshotPort, WorkspaceLeasePort,
};
use p2a_schema::fingerprint_topology;

use super::requests::{RestoreVersionWithApprovalRequest, RestoreVersionWithV6CasInput};
use crate::approval_tokens::{ApprovalTokenService, IssueActionTokenRequest};
use crate::audit_trail::AuditSequenceCounter;
use crate::catalog_service::CatalogService;
use crate::workspace_service::{
    DocumentLifecycleService, RestoreVersionRequest, RestoreVersionResult,
    RestoreVersionV6CasRequest, UndoRedoResult, UndoRedoService, VersionDiffBundle,
    VersionHistoryService,
};
use crate::ApplicationError;

/// Narrow inbound port for immutable version history, diffing, restore, and logical Undo/Redo (`S2-2`).
pub trait VersionHistoryPort {
    fn list_versions(
        &self,
        document_id: &str,
    ) -> Result<Vec<DocumentVersionSummary>, ApplicationError>;

    fn get_version_diff(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<VersionDiffBundle, ApplicationError>;

    fn restore_version_with_approval(
        &self,
        req: RestoreVersionWithApprovalRequest<'_>,
    ) -> Result<RestoreVersionResult, ApplicationError>;

    fn get_history_state(
        &self,
        document_id: &str,
    ) -> Result<HistoryCursorStateView, ApplicationError>;

    fn undo_document(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<UndoRedoResult, ApplicationError>;

    fn redo_document(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<UndoRedoResult, ApplicationError>;
}

pub type HistoryCursorStateView = p2a_ports::DocumentHistoryState;

/// Cohesive facade for version history, structural diffing, approved restore, and Undo/Redo (`S2-2`).
#[derive(Clone)]
pub struct VersionHistoryFacade<'a> {
    pub(crate) catalog: &'a Arc<CatalogService>,
    pub(crate) doc_reads: &'a dyn DocumentReadPort,
    pub(crate) doc_writes: &'a dyn DocumentWritePort,
    pub(crate) history_cursor: &'a dyn HistoryCursorPort,
    pub(crate) versions: &'a dyn VersionSnapshotPort,
    pub(crate) audit: &'a dyn AuditLogPort,
    pub(crate) policy: &'a dyn PolicyPort,
    pub(crate) approval_verifier: &'a dyn ApprovalTokenVerifierPort,
    pub(crate) workspace_lease: &'a dyn WorkspaceLeasePort,
    pub(crate) entropy: &'a dyn EntropySourcePort,
    pub(crate) audit_seq: &'a Arc<AuditSequenceCounter>,
}

impl std::fmt::Debug for VersionHistoryFacade<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VersionHistoryFacade").finish()
    }
}

impl<'a> VersionHistoryFacade<'a> {
    fn lifecycle(&self) -> DocumentLifecycleService<'a> {
        DocumentLifecycleService::new(
            self.doc_reads,
            self.doc_writes,
            self.history_cursor,
            self.versions,
            self.audit,
            self.policy,
            self.entropy,
        )
        .with_workspace_lease(self.workspace_lease)
        .with_audit_counter(Arc::clone(self.audit_seq))
    }

    fn history(&self) -> VersionHistoryService<'a> {
        VersionHistoryService::new(self.lifecycle())
    }

    fn undo_redo(&self) -> UndoRedoService<'a> {
        UndoRedoService::new(self.lifecycle())
    }

    pub fn list_versions(
        &self,
        document_id: &str,
    ) -> Result<Vec<DocumentVersionSummary>, ApplicationError> {
        self.history().list_versions(document_id)
    }

    pub fn get_version_diff(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<VersionDiffBundle, ApplicationError> {
        self.history()
            .diff_version_against_live(document_id, version_id, self.catalog)
    }

    pub fn restore_version_with_approval(
        &self,
        req: RestoreVersionWithApprovalRequest<'_>,
    ) -> Result<RestoreVersionResult, ApplicationError> {
        let is_non_human = matches!(
            req.actor,
            ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
        );
        let resolved_token = match req.approval_token {
            Some(tok) => tok.clone(),
            None => {
                if !req.approved || is_non_human {
                    return Err(ApplicationError::ApprovalRejected {
                        reason:
                            "explicit human approval is required to restore a historical version"
                                .to_string(),
                    });
                }
                let Some(live_doc) = self.doc_reads.get_document(req.document_id)? else {
                    return Err(ApplicationError::Port(PortError::not_found(format!(
                        "document '{}' not found",
                        req.document_id
                    ))));
                };
                let live_fp = fingerprint_topology(&live_doc)?;
                let nonce = hex::encode(self.entropy.random_nonce_128()?);
                ApprovalTokenService::issue_signed_action_token_req(
                    IssueActionTokenRequest {
                        proposal_id: req.version_id,
                        action: ApprovalAction::RestoreVersion,
                        actor: req.actor.clone(),
                        document_id: req.document_id,
                        expected_revision: req.expected_revision,
                        topology_fingerprint: &live_fp,
                        now_epoch_secs: req.now_epoch_secs,
                        ttl_secs: 300,
                        nonce,
                    },
                    self.approval_verifier,
                )?
            }
        };
        self.history().restore_version(RestoreVersionRequest {
            document_id: req.document_id,
            version_id: req.version_id,
            expected_revision: req.expected_revision,
            actor: req.actor,
            approval_token: &resolved_token,
            verifier: self.approval_verifier,
            now_epoch_secs: req.now_epoch_secs,
        })
    }

    pub fn restore_version_with_v6_cas(
        &self,
        req: RestoreVersionWithV6CasInput<'_>,
    ) -> Result<RestoreVersionResult, ApplicationError> {
        self.history()
            .restore_version_with_v6_cas(RestoreVersionV6CasRequest {
                document_id: req.document_id,
                version_id: req.version_id,
                expected_revision: req.expected_revision,
                actor: req.actor,
                approval_token: req.approval_token,
                verifier: self.approval_verifier,
                now_epoch_secs: req.now_epoch_secs,
                run_cas: req.run_cas,
                proposal_run_id: req.proposal_id,
            })
    }

    pub fn get_history_state(
        &self,
        document_id: &str,
    ) -> Result<HistoryCursorStateView, ApplicationError> {
        self.undo_redo().get_history_state(document_id)
    }

    pub fn undo_document(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<UndoRedoResult, ApplicationError> {
        self.undo_redo().undo_document(
            document_id,
            expected_revision,
            actor,
            approval_token,
            self.approval_verifier,
            now_epoch_secs,
        )
    }

    pub fn redo_document(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<UndoRedoResult, ApplicationError> {
        self.undo_redo().redo_document(
            document_id,
            expected_revision,
            actor,
            approval_token,
            self.approval_verifier,
            now_epoch_secs,
        )
    }
}

impl VersionHistoryPort for VersionHistoryFacade<'_> {
    fn list_versions(
        &self,
        document_id: &str,
    ) -> Result<Vec<DocumentVersionSummary>, ApplicationError> {
        Self::list_versions(self, document_id)
    }

    fn get_version_diff(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<VersionDiffBundle, ApplicationError> {
        Self::get_version_diff(self, document_id, version_id)
    }

    fn restore_version_with_approval(
        &self,
        req: RestoreVersionWithApprovalRequest<'_>,
    ) -> Result<RestoreVersionResult, ApplicationError> {
        Self::restore_version_with_approval(self, req)
    }

    fn get_history_state(
        &self,
        document_id: &str,
    ) -> Result<HistoryCursorStateView, ApplicationError> {
        Self::get_history_state(self, document_id)
    }

    fn undo_document(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<UndoRedoResult, ApplicationError> {
        Self::undo_document(
            self,
            document_id,
            expected_revision,
            actor,
            approval_token,
            now_epoch_secs,
        )
    }

    fn redo_document(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<UndoRedoResult, ApplicationError> {
        Self::redo_document(
            self,
            document_id,
            expected_revision,
            actor,
            approval_token,
            now_epoch_secs,
        )
    }
}
