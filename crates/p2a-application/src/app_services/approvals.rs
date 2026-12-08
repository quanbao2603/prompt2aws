//! Approval-gated document, version restore, and AI commit facades on `AppServices`
//! (`F-R17-08`).
//!
//! All `PolicyPort` and `ApprovalTokenVerifierPort` interactions stay inside `p2a-application`
//! so inbound `apps/*` never hold or invoke raw policy/verifier ports directly.
//! Page-delete and topology-patch approval facades live in `approvals_patch.rs`.

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalToken, DocumentSummary,
    DocumentVersionSummary, PortError, ProposedAction, RunCasSpec,
};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};

use super::AppServices;
use crate::ai_service::{
    AiArchitectureService, AiProposalPreview, CommitProposalRequest, CommitProposalResult,
};
use crate::workspace_service::{
    DeleteDocumentApprovalChallenge, ReplaceDocumentPreview, RestoreVersionResult,
    VersionDiffBundle, WorkspaceDocumentService,
};
use crate::ApplicationError;

pub(super) fn is_non_human_actor(actor: &ApprovalActor) -> bool {
    matches!(
        actor,
        ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
    )
}

impl AppServices {
    /// Evaluates `PolicyPort` for `actor` and `action` without exposing the raw port.
    pub fn evaluate_approval(
        &self,
        actor: &ApprovalActor,
        action: &ProposedAction,
    ) -> ApprovalDecision {
        self.policy.evaluate_approval(actor, action)
    }

    /// Commits an AI proposal statelessly (without persisting to workspace SQLite, e.g. CLI `--out`).
    pub fn commit_ai_proposal_stateless(
        &self,
        base_doc: &ArchitectureDocument,
        preview: &AiProposalPreview,
        req: &CommitProposalRequest,
    ) -> Result<CommitProposalResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy.as_ref()).commit_proposal(
            base_doc,
            preview,
            req,
            self.approval_verifier.as_ref(),
        )
    }

    /// Lists persisted workspace document summaries.
    pub fn list_documents(&self) -> Result<Vec<DocumentSummary>, ApplicationError> {
        self.workspace().list_documents()
    }

    /// Opens a persisted workspace document by ID.
    pub fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, ApplicationError> {
        self.workspace().open_document(id)
    }

    /// Saves a whole document using limits, 4-layer validation, CAS, and optional destructive token.
    pub fn save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        actor: &ApprovalActor,
        summary: &str,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let snap = self.catalog.snapshot();
        self.workspace().save_document(
            expected_revision,
            doc,
            &snap,
            actor,
            summary,
            approval_token,
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }

    /// Saves a whole document, optionally minting a one-time destructive approval token for human
    /// actors when `approve_destructive == true` and `expected_revision.is_some()`.
    #[allow(clippy::too_many_arguments)]
    pub fn save_document_with_approval(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        actor: &ApprovalActor,
        summary: &str,
        approve_destructive: bool,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let snap = self.catalog.snapshot();
        let ws = self.workspace();
        let resolved_token = if let Some(tok) = approval_token {
            Some(tok.clone())
        } else if approve_destructive && expected_revision.is_some() {
            let nonce = self.random_nonce_hex()?;
            let preview = ws.preview_replace_document(
                expected_revision,
                doc,
                &snap,
                actor,
                Some(nonce),
                self.approval_verifier.as_ref(),
                now_epoch_secs,
            )?;
            if let Some(reason) = preview.approval_denied_reason {
                return Err(ApplicationError::ApprovalRejected { reason });
            }
            preview.approval_token
        } else {
            None
        };
        ws.save_document(
            expected_revision,
            doc,
            &snap,
            actor,
            summary,
            resolved_token.as_ref(),
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }

    /// Non-mutating validation + destructive diff preview (optionally issuing an approval token).
    pub fn preview_replace_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        actor: &ApprovalActor,
        issue_approval_token: bool,
        now_epoch_secs: u64,
    ) -> Result<ReplaceDocumentPreview, ApplicationError> {
        let nonce = if issue_approval_token {
            Some(self.random_nonce_hex()?)
        } else {
            None
        };
        let snap = self.catalog.snapshot();
        self.workspace().preview_replace_document(
            expected_revision,
            doc,
            &snap,
            actor,
            nonce,
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }

    /// Issues a one-time HMAC `ApprovalToken` challenge for deleting `document_id`.
    pub fn request_delete_document_approval(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<DeleteDocumentApprovalChallenge, ApplicationError> {
        let nonce = self.random_nonce_hex()?;
        self.workspace().request_delete_document_approval(
            document_id,
            expected_revision,
            actor,
            nonce,
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }

    /// Deletes a persisted document atomically after CAS + HMAC approval verification.
    pub fn delete_document_approved(
        &self,
        expected_revision: u64,
        document_id: &str,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, ApplicationError> {
        self.workspace().delete_document_approved(
            expected_revision,
            document_id,
            actor,
            approval_token,
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }

    /// Lists immutable version summaries for `document_id`.
    pub fn list_versions(
        &self,
        document_id: &str,
    ) -> Result<Vec<DocumentVersionSummary>, ApplicationError> {
        self.workspace().list_versions(document_id)
    }

    /// Computes live-vs-historical version diff and layouts using the live catalog snapshot.
    pub fn get_version_diff(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<VersionDiffBundle, ApplicationError> {
        self.workspace()
            .diff_version_against_live(document_id, version_id, &self.catalog)
    }

    /// Restores a historical version with explicit human approval or signed `ApprovalToken`.
    #[allow(clippy::too_many_arguments)]
    pub fn restore_version_with_approval(
        &self,
        document_id: &str,
        version_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approved: bool,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<RestoreVersionResult, ApplicationError> {
        let ws = self.workspace();
        let resolved_token = match approval_token {
            Some(tok) => tok.clone(),
            None => {
                if !approved || is_non_human_actor(actor) {
                    return Err(ApplicationError::ApprovalRejected {
                        reason:
                            "explicit human approval is required to restore a historical version"
                                .to_string(),
                    });
                }
                let Some(live_doc) = ws.open_document(document_id)? else {
                    return Err(ApplicationError::Port(PortError::not_found(format!(
                        "document '{document_id}' not found"
                    ))));
                };
                let live_fp = fingerprint_topology(&live_doc)?;
                let nonce = self.random_nonce_hex()?;
                WorkspaceDocumentService::issue_signed_action_token(
                    version_id,
                    ApprovalAction::RestoreVersion,
                    actor.clone(),
                    document_id,
                    expected_revision,
                    &live_fp,
                    now_epoch_secs,
                    300,
                    nonce,
                    self.approval_verifier.as_ref(),
                )?
            }
        };
        ws.restore_version(
            document_id,
            version_id,
            expected_revision,
            actor,
            &resolved_token,
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }

    /// Restores a historical version with DB v6 `runtime_runs` `state_revision` CAS + terminal receipt.
    #[allow(clippy::too_many_arguments)]
    pub fn restore_version_with_v6_cas(
        &self,
        document_id: &str,
        version_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: &ApprovalToken,
        now_epoch_secs: u64,
        run_cas: Option<RunCasSpec<'_>>,
        proposal_id: Option<&str>,
    ) -> Result<RestoreVersionResult, ApplicationError> {
        self.workspace().restore_version_with_v6_cas(
            document_id,
            version_id,
            expected_revision,
            actor,
            approval_token,
            self.approval_verifier.as_ref(),
            now_epoch_secs,
            run_cas,
            proposal_id,
        )
    }
}
