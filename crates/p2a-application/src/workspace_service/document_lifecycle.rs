//! Approval-gated document deletion lifecycle for [`DocumentLifecycleService`] (`WLP-2`).

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalToken, AuditEventRecord,
    DocumentSummary, PortError, ProposedAction, VerifyApprovalTokenRequest, WorkspaceLeaseGuard,
};
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};

use crate::ai_service::approval_tokens::{ApprovalTokenService, IssueActionTokenRequest};
use crate::workspace_service::{
    DeleteDocumentApprovedRequest, DeleteDocumentWithReceiptRequest, DocumentLifecycleService,
    RequestDeleteDocumentApprovalRequest, VersionHistoryService,
};
use crate::ApplicationError;

/// Canonical `proposal_id` bound into `ApprovalToken`s for deleting a document at `expected_revision`.
pub fn delete_document_proposal_id(doc_id: &str, expected_revision: u64) -> String {
    format!("delete_doc:{doc_id}:r{expected_revision}")
}

/// Deterministic topology fingerprint used when issuing and verifying delete-document `ApprovalToken`s.
pub fn delete_document_fingerprint(doc: &ArchitectureDocument) -> String {
    fingerprint_topology(doc).unwrap_or_else(|_| "empty_topo".to_string())
}

/// Signed challenge returned by [`DocumentLifecycleService::request_delete_document_approval`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteDocumentApprovalChallenge {
    pub proposal_id: String,
    pub approval_token: ApprovalToken,
    pub topology_fingerprint: String,
    pub expires_at_epoch_secs: u64,
}

impl<'a> DocumentLifecycleService<'a> {
    /// Issues a one-time HMAC-signed `ApprovalToken` bound to `delete_doc:{doc_id}:r{expected_revision}`
    /// after verifying document existence, CAS revision, and `PolicyPort`.
    pub fn request_delete_document_approval(
        &self,
        req: RequestDeleteDocumentApprovalRequest<'_>,
    ) -> Result<DeleteDocumentApprovalChallenge, ApplicationError> {
        let RequestDeleteDocumentApprovalRequest {
            document_id,
            expected_revision,
            actor,
            nonce,
            verifier,
            now_epoch_secs,
        } = req;
        let Some(doc) = self
            .doc_reads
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

        let approval_token = ApprovalTokenService::issue_signed_action_token_req(
            IssueActionTokenRequest {
                proposal_id: &proposal_id,
                action: ApprovalAction::DeleteDocument,
                actor,
                document_id,
                expected_revision,
                topology_fingerprint: &fp,
                now_epoch_secs,
                ttl_secs: 300,
                nonce,
            },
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
    pub fn delete_document_approved(
        &self,
        req: DeleteDocumentApprovedRequest<'_>,
    ) -> Result<DocumentSummary, ApplicationError> {
        let DeleteDocumentApprovedRequest {
            expected_revision,
            document_id,
            actor,
            approval_token,
            verifier,
            now_epoch_secs,
        } = req;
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
            .doc_reads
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
                if let Err(err) = verifier.verify_and_consume(&VerifyApprovalTokenRequest {
                    token,
                    expected_proposal_id: &proposal_id,
                    expected_action: ApprovalAction::DeleteDocument,
                    expected_actor: actor,
                    expected_doc_id: document_id,
                    expected_revision,
                    expected_fingerprint: &fp,
                    now_epoch_secs,
                }) {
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

        self.doc_writes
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
    pub fn delete_document_with_receipt_atomic(
        &self,
        req: DeleteDocumentWithReceiptRequest<'_>,
    ) -> Result<DocumentSummary, ApplicationError> {
        let lease = self.acquire_write_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        self.delete_document_with_receipt_atomic_inner(req, lease.as_ref())
    }

    pub(crate) fn delete_document_with_receipt_atomic_inner(
        &self,
        req: DeleteDocumentWithReceiptRequest<'_>,
        lease: Option<&WorkspaceLeaseGuard>,
    ) -> Result<DocumentSummary, ApplicationError> {
        let DeleteDocumentWithReceiptRequest {
            expected_revision,
            document_id,
            actor,
            approval_token,
            verifier,
            run_cas,
            receipt,
            now_epoch_secs,
        } = req;
        if let Some(held) = lease {
            let _ = held.info();
        } else if self.workspace_lease.is_some() {
            return Err(ApplicationError::Port(PortError::conflict(
                "delete_document_with_receipt_atomic_inner requires an outer workspace write lease",
            )));
        }
        if matches!(
            actor,
            ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
        ) {
            return Err(ApplicationError::ApprovalRejected {
                reason: "MCP/AI agents cannot approve or execute delete_document".to_string(),
            });
        }
        let Some(doc) = self
            .doc_reads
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
            .verify_and_consume(&VerifyApprovalTokenRequest {
                token: approval_token,
                expected_proposal_id: &delete_proposal_id,
                expected_action: ApprovalAction::DeleteDocument,
                expected_actor: &approval_token.actor,
                expected_doc_id: document_id,
                expected_revision,
                expected_fingerprint: &fp,
                now_epoch_secs,
            })
            .map_err(|err| ApplicationError::ApprovalRejected {
                reason: err.message,
            })?;

        let actor_label = actor.audit_label();
        let audit_event = AuditEventRecord {
            event_id: self.next_audit_event_id("delete_document")?,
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
        self.doc_writes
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

impl<'a> DocumentLifecycleService<'a> {
    pub fn list_documents(&self) -> Result<Vec<DocumentSummary>, ApplicationError> {
        self.doc_reads
            .list_documents()
            .map_err(ApplicationError::Port)
    }

    pub fn open_document(
        &self,
        id: &str,
    ) -> Result<Option<ArchitectureDocument>, ApplicationError> {
        self.doc_reads
            .get_document(id)
            .map_err(ApplicationError::Port)
    }

    /// Lists redacted audit events (optionally filtered by `document_id`).
    pub fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ApplicationError> {
        self.audit
            .list_events(document_id, limit)
            .map_err(ApplicationError::Port)
    }
}

impl<'a> VersionHistoryService<'a> {
    /// Lists redacted audit events (optionally filtered by `document_id`).
    pub fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ApplicationError> {
        self.lifecycle.list_audit_events(document_id, limit)
    }
}
