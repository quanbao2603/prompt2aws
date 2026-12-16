//! Approval token issuance and Edit-Gate-guarded commit flow for `AiArchitectureService`.

use p2a_ai::{AiError, SemanticHealStatus};
use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort,
    VerifyApprovalTokenRequest,
};
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use super::types::{
    hash_id, AiProposalPreview, CommitProposalRequest, CommitProposalResult, ProposalAuditEvent,
};
use super::AiArchitectureService;
use crate::ApplicationError;

impl<'a> AiArchitectureService<'a> {
    /// Mints a semantically-bound approval token for a preview ready for human confirmation.
    pub fn issue_approval_token(
        preview: &AiProposalPreview,
        actor: ApprovalActor,
    ) -> Result<ApprovalToken, ApplicationError> {
        if preview.status != SemanticHealStatus::ReadyForApproval {
            return Err(ApplicationError::ApprovalRejected {
                reason: "cannot issue approval token for a proposal that failed validation or conflicted".to_string(),
            });
        }
        let token_id = hash_id(&[
            "tok",
            &preview.provenance.proposal_id,
            &actor.audit_label(),
            &preview.provenance.nonce,
        ]);
        Ok(ApprovalToken {
            token_id,
            proposal_id: preview.provenance.proposal_id.clone(),
            action: "commit_ai_proposal".to_string(),
            actor,
            document_id: preview.provenance.document_id.clone(),
            expected_revision: preview.provenance.base_document_revision,
            topology_fingerprint: preview.provenance.base_topology_fingerprint.clone(),
            expires_at_epoch_secs: preview.provenance.expires_at_epoch_secs,
            nonce: preview.provenance.nonce.clone(),
            signature: None,
        })
    }

    /// Mints and cryptographically signs an approval token via `ApprovalTokenVerifierPort` (`P0-2`).
    pub fn issue_signed_approval_token(
        preview: &AiProposalPreview,
        actor: ApprovalActor,
        verifier: &dyn ApprovalTokenVerifierPort,
    ) -> Result<ApprovalToken, ApplicationError> {
        let mut token = Self::issue_approval_token(preview, actor)?;
        verifier.sign_token(&mut token)?;
        Ok(token)
    }

    /// Commits an approved proposal against `current_doc`, strictly enforcing:
    /// 1. Proposal status is `ReadyForApproval` (never commits failed/conflicted AI output).
    /// 2. Edit Gate: `current_doc` revision and `topology_fingerprint` still match base.
    /// 3. Cryptographic HMAC signature, semantic binding, expiry, and one-time nonce replay
    ///    protection via `ApprovalTokenVerifierPort` (`AGENTS.md` §16.0, `P0-2`).
    pub fn commit_proposal(
        &self,
        current_doc: &ArchitectureDocument,
        preview: &AiProposalPreview,
        req: &CommitProposalRequest,
        verifier: &dyn ApprovalTokenVerifierPort,
    ) -> Result<CommitProposalResult, ApplicationError> {
        if preview.status != SemanticHealStatus::ReadyForApproval {
            return Err(ApplicationError::ApprovalRejected {
                reason: "cannot commit proposal: status is not ReadyForApproval".to_string(),
            });
        }
        if preview.approval_decision.is_denied() {
            return Err(ApplicationError::ApprovalRejected {
                reason: "policy denied commit for this actor/action".to_string(),
            });
        }

        // Optimistic concurrency + Edit Gate check against live document.
        let live_fp = fingerprint_topology(current_doc).map_err(|err| {
            ApplicationError::Ai(AiError::InvalidInput {
                code: "AI_SCHEMA_ERROR",
                message: err.to_string(),
            })
        })?;
        if current_doc.document_revision != req.expected_document_revision
            || current_doc.document_revision != preview.provenance.base_document_revision
            || live_fp != req.expected_topology_fingerprint
            || live_fp != preview.provenance.base_topology_fingerprint
        {
            return Err(ApplicationError::EditGateConflict {
                expected_revision: preview.provenance.base_document_revision,
                actual_revision: current_doc.document_revision,
                expected_fingerprint: preview.provenance.base_topology_fingerprint.clone(),
                actual_fingerprint: live_fp,
            });
        }

        let token =
            req.approval_token
                .as_ref()
                .ok_or_else(|| ApplicationError::ApprovalRejected {
                    reason: "explicit ApprovalToken is required before committing AI proposal"
                        .to_string(),
                })?;

        let mut committed = preview.proposed_document.clone().ok_or_else(|| {
            ApplicationError::ApprovalRejected {
                reason: "proposal has no proposed_document".to_string(),
            }
        })?;
        committed.document_revision = current_doc.document_revision.saturating_add(1);
        let committed = canonicalize_document(&committed);
        let validation = ArchitectureValidator::new(self.catalog)
            .validate(&committed, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        verifier
            .verify_and_consume(&VerifyApprovalTokenRequest {
                token,
                expected_proposal_id: &preview.provenance.proposal_id,
                expected_action: ApprovalAction::CommitAiProposal,
                expected_actor: &req.actor,
                expected_doc_id: &current_doc.meta.id,
                expected_revision: current_doc.document_revision,
                expected_fingerprint: &live_fp,
                now_epoch_secs: req.now_epoch_secs,
            })
            .map_err(|err| ApplicationError::ApprovalRejected {
                reason: err.message,
            })?;

        let new_fp = fingerprint_topology(&committed).map_err(|err| {
            ApplicationError::Ai(AiError::InvalidInput {
                code: "AI_SCHEMA_ERROR",
                message: err.to_string(),
            })
        })?;

        Ok(CommitProposalResult {
            document: committed,
            audit_event: ProposalAuditEvent {
                proposal_id: preview.provenance.proposal_id.clone(),
                action: "commit_ai_proposal".to_string(),
                actor: req.actor.audit_label(),
                document_id: current_doc.meta.id.clone(),
                from_revision: current_doc.document_revision,
                to_revision: current_doc.document_revision.saturating_add(1),
                topology_fingerprint: new_fp,
                provider_id: preview.provenance.provider_id.clone(),
                model_id: preview.provenance.model_id.clone(),
                token_nonce: token.nonce.clone(),
            },
        })
    }
}
