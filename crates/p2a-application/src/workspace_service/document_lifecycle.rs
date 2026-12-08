//! Approval-gated document deletion lifecycle for `WorkspaceDocumentService` (`WLP-2`).

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalToken, ApprovalTokenVerifierPort,
    AuditEventRecord, DocumentSummary, PortError, ProposalTerminalReceipt, ProposedAction,
    RunCasSpec, WorkspaceLeaseGuard,
};
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};

use super::WorkspaceDocumentService;
use crate::ApplicationError;

/// Canonical `proposal_id` bound into `ApprovalToken`s for deleting a document at `expected_revision`.
pub fn delete_document_proposal_id(doc_id: &str, expected_revision: u64) -> String {
    format!("delete_doc:{doc_id}:r{expected_revision}")
}

/// Deterministic topology fingerprint used when issuing and verifying delete-document `ApprovalToken`s.
pub fn delete_document_fingerprint(doc: &ArchitectureDocument) -> String {
    fingerprint_topology(doc).unwrap_or_else(|_| "empty_topo".to_string())
}

/// Signed challenge returned by `WorkspaceDocumentService::request_delete_document_approval`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteDocumentApprovalChallenge {
    pub proposal_id: String,
    pub approval_token: ApprovalToken,
    pub topology_fingerprint: String,
    pub expires_at_epoch_secs: u64,
}

impl<'a> WorkspaceDocumentService<'a> {
    /// Issues a one-time HMAC-signed `ApprovalToken` bound to `delete_doc:{doc_id}:r{expected_revision}`
    /// after verifying document existence, CAS revision, and `PolicyPort`.
    #[allow(clippy::too_many_arguments)]
    pub fn request_delete_document_approval(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: ApprovalActor,
        nonce: String,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
    ) -> Result<DeleteDocumentApprovalChallenge, ApplicationError> {
        let Some(doc) = self
            .docs
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            ))));
        };

        let fp = delete_document_fingerprint(&doc);
        if doc.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: doc.document_revision,
                expected_fingerprint: fp.clone(),
                actual_fingerprint: fp,
            });
        }

        let proposal_id = delete_document_proposal_id(document_id, expected_revision);
        if let ApprovalDecision::Denied { reason } = self.policy.evaluate_approval(
            &actor,
            &ProposedAction::DeleteDocument {
                document_id: document_id.to_string(),
            },
        ) {
            self.record_audit(
                Some(document_id),
                &actor,
                "delete_document",
                "denied",
                serde_json::json!({
                    "expected_revision": expected_revision,
                    "proposal_id": proposal_id,
                    "reason": reason
                }),
                now_epoch_secs,
            )?;
            return Err(ApplicationError::ApprovalRejected { reason });
        }

        let approval_token = Self::issue_signed_action_token(
            &proposal_id,
            ApprovalAction::DeleteDocument,
            actor,
            document_id,
            expected_revision,
            &fp,
            now_epoch_secs,
            300,
            nonce,
            verifier,
        )?;
        let expires_at_epoch_secs = approval_token.expires_at_epoch_secs;
        Ok(DeleteDocumentApprovalChallenge {
            proposal_id,
            approval_token,
            topology_fingerprint: fp,
            expires_at_epoch_secs,
        })
    }

    /// Deletes a document after verifying CAS `expected_revision`, `PolicyPort`, and cryptographic
    /// one-time `ApprovalTokenVerifierPort` (`WLP-2`, `AGENTS.md` §8 & §16.0).
    #[allow(clippy::too_many_arguments)]
    pub fn delete_document_approved(
        &self,
        expected_revision: u64,
        document_id: &str,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, ApplicationError> {
        let _lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        if matches!(
            actor,
            ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
        ) {
            return Err(ApplicationError::ApprovalRejected {
                reason: "MCP/AI agents cannot approve or execute delete_document".to_string(),
            });
        }
        let Some(doc) = self
            .docs
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            ))));
        };

        let fp = delete_document_fingerprint(&doc);
        if doc.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: doc.document_revision,
                expected_fingerprint: fp.clone(),
                actual_fingerprint: fp,
            });
        }

        let summary = DocumentSummary {
            id: doc.meta.id.clone(),
            title: doc.meta.title.clone(),
            schema_version: doc.schema_version,
            spec_revision: doc.spec_revision.clone(),
            document_revision: doc.document_revision,
            topology_fingerprint: fp.clone(),
            full_fingerprint: fingerprint_full(&doc).unwrap_or_default(),
            updated_at_epoch_secs: now_epoch_secs,
        };

        let proposal_id = delete_document_proposal_id(document_id, expected_revision);
        let decision = self.policy.evaluate_approval(
            actor,
            &ProposedAction::DeleteDocument {
                document_id: document_id.to_string(),
            },
        );
        match decision {
            ApprovalDecision::Denied { reason } => {
                self.record_audit(
                    Some(document_id),
                    actor,
                    "delete_document",
                    "denied",
                    serde_json::json!({
                        "expected_revision": expected_revision,
                        "proposal_id": proposal_id,
                        "reason": reason
                    }),
                    now_epoch_secs,
                )?;
                return Err(ApplicationError::ApprovalRejected { reason });
            }
            ApprovalDecision::RequiresApproval { .. } => {
                let Some(token) = approval_token else {
                    self.record_audit(
                        Some(document_id),
                        actor,
                        "delete_document",
                        "requires_approval",
                        serde_json::json!({
                            "expected_revision": expected_revision,
                            "proposal_id": proposal_id
                        }),
                        now_epoch_secs,
                    )?;
                    return Err(ApplicationError::ApprovalRejected {
                        reason: "explicit approval token is required to delete document"
                            .to_string(),
                    });
                };
                if let Err(err) = verifier.verify_and_consume(
                    token,
                    &proposal_id,
                    ApprovalAction::DeleteDocument,
                    actor,
                    document_id,
                    expected_revision,
                    &fp,
                    now_epoch_secs,
                ) {
                    self.record_audit(
                        Some(document_id),
                        actor,
                        "delete_document",
                        "approval_rejected",
                        serde_json::json!({
                            "expected_revision": expected_revision,
                            "proposal_id": proposal_id,
                            "reason": err.message
                        }),
                        now_epoch_secs,
                    )?;
                    return Err(ApplicationError::ApprovalRejected {
                        reason: err.message,
                    });
                }
            }
            ApprovalDecision::Allowed => {}
        }

        self.docs
            .delete_document(expected_revision, document_id)
            .map_err(ApplicationError::Port)?;
        self.record_audit(
            Some(document_id),
            actor,
            "delete_document",
            "succeeded",
            serde_json::json!({
                "expected_revision": expected_revision,
                "proposal_id": proposal_id,
                "fingerprint": fp
            }),
            now_epoch_secs,
        )?;
        Ok(summary)
    }

    /// Atomically deletes a document along with its terminal receipt, audit event, and `runtime_runs`
    /// `state_revision` CAS inside ONE SQLite `BEGIN IMMEDIATE` transaction (`ADR-013`).
    #[allow(clippy::too_many_arguments)]
    pub fn delete_document_with_receipt_atomic(
        &self,
        expected_revision: u64,
        document_id: &str,
        actor: &ApprovalActor,
        approval_token: &ApprovalToken,
        verifier: &dyn ApprovalTokenVerifierPort,
        run_cas: RunCasSpec<'_>,
        receipt: &ProposalTerminalReceipt,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, ApplicationError> {
        let lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        self.delete_document_with_receipt_atomic_inner(
            expected_revision,
            document_id,
            actor,
            approval_token,
            verifier,
            run_cas,
            receipt,
            now_epoch_secs,
            lease.as_ref(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn delete_document_with_receipt_atomic_inner(
        &self,
        expected_revision: u64,
        document_id: &str,
        actor: &ApprovalActor,
        approval_token: &ApprovalToken,
        verifier: &dyn ApprovalTokenVerifierPort,
        run_cas: RunCasSpec<'_>,
        receipt: &ProposalTerminalReceipt,
        now_epoch_secs: u64,
        _lease: Option<&WorkspaceLeaseGuard>,
    ) -> Result<DocumentSummary, ApplicationError> {
        let _lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        if matches!(
            actor,
            ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
        ) {
            return Err(ApplicationError::ApprovalRejected {
                reason: "MCP/AI agents cannot approve or execute delete_document".to_string(),
            });
        }
        let Some(doc) = self
            .docs
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            ))));
        };
        let fp = delete_document_fingerprint(&doc);
        if doc.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: doc.document_revision,
                expected_fingerprint: fp.clone(),
                actual_fingerprint: fp,
            });
        }
        let summary = DocumentSummary {
            id: doc.meta.id.clone(),
            title: doc.meta.title.clone(),
            schema_version: doc.schema_version,
            spec_revision: doc.spec_revision.clone(),
            document_revision: doc.document_revision,
            topology_fingerprint: fp.clone(),
            full_fingerprint: fingerprint_full(&doc).unwrap_or_default(),
            updated_at_epoch_secs: now_epoch_secs,
        };
        let delete_proposal_id = delete_document_proposal_id(document_id, expected_revision);
        verifier
            .verify_and_consume(
                approval_token,
                &delete_proposal_id,
                ApprovalAction::DeleteDocument,
                &approval_token.actor,
                document_id,
                expected_revision,
                &fp,
                now_epoch_secs,
            )
            .map_err(|err| ApplicationError::ApprovalRejected {
                reason: err.message,
            })?;

        let actor_label = actor.audit_label();
        let audit_event = AuditEventRecord {
            event_id: super::next_audit_event_id("delete_document", self.entropy)?,
            document_id: Some(document_id.to_string()),
            actor: actor_label,
            action: "delete_document".to_string(),
            status: "succeeded".to_string(),
            details_redacted: serde_json::json!({
                "expected_revision": expected_revision,
                "proposal_id": run_cas.run_id,
                "delete_binding_id": delete_proposal_id,
                "fingerprint": fp
            }),
            created_at_epoch_secs: now_epoch_secs,
        };
        self.docs
            .delete_document_with_receipt_atomic(
                expected_revision,
                document_id,
                &audit_event,
                Some(run_cas),
                receipt,
            )
            .map_err(ApplicationError::Port)?;
        Ok(summary)
    }
}
