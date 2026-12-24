//! Application-owned logical Undo/Redo over persistent parent version chains (`F-R17-06`, `Q-R17-3`).

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, AuditEventRecord,
    DocumentHistoryCursor, DocumentHistoryState, DocumentSummary, PortError, ProposedAction,
    VerifyApprovalTokenRequest, MAX_REDO_STACK,
};
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};

use crate::ai_service::approval_tokens::{ApprovalTokenService, IssueActionTokenRequest};
use crate::workspace_service::{DocumentLifecycleService, UndoRedoService};
use crate::ApplicationError;

struct UndoRedoApprovalRequest<'a> {
    audit_action: &'a str,
    document_id: &'a str,
    target_version_id: &'a str,
    target_version_revision: u64,
    expected_revision: u64,
    live_fp: &'a str,
    actor: &'a ApprovalActor,
    approval_token: Option<&'a ApprovalToken>,
    verifier: &'a dyn ApprovalTokenVerifierPort,
    now_epoch_secs: u64,
}

/// Result of a logical Undo or Redo transition (`F-R17-06`).
#[derive(Debug, Clone)]
pub struct UndoRedoResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub target_version_id: String,
    pub target_version_revision: u64,
    pub history: DocumentHistoryState,
}

impl<'a> UndoRedoService<'a> {
    pub fn new(lifecycle: DocumentLifecycleService<'a>) -> Self {
        Self { lifecycle }
    }

    /// Returns the document's immutable version list paired with its persistent logical history cursor.
    pub fn get_history_state(
        &self,
        document_id: &str,
    ) -> Result<DocumentHistoryState, ApplicationError> {
        let versions = self
            .lifecycle
            .versions
            .list_versions(document_id)
            .map_err(ApplicationError::Port)?;
        let cursor_opt = self
            .lifecycle
            .history_cursor
            .get_history_cursor(document_id)
            .map_err(ApplicationError::Port)?;
        let current_version_id = match &cursor_opt {
            Some(cursor) => cursor.current_version_id.clone(),
            None => versions.first().map(|v| v.version_id.clone()),
        };
        let undo_target_version_id = current_version_id
            .as_deref()
            .and_then(|cur_id| versions.iter().find(|v| v.version_id == cur_id))
            .and_then(|cur| cur.parent_version_id.clone())
            .filter(|pid| versions.iter().any(|v| v.version_id == *pid));

        let mut redo_stack = cursor_opt.map(|c| c.redo_stack).unwrap_or_default();
        if redo_stack.len() > MAX_REDO_STACK {
            redo_stack.truncate(MAX_REDO_STACK);
        }
        let redo_target_version_id = redo_stack
            .first()
            .cloned()
            .filter(|rid| versions.iter().any(|v| v.version_id == *rid));
        let can_undo = undo_target_version_id.is_some();
        let can_redo = redo_target_version_id.is_some();
        let redo_count = redo_stack.len();

        Ok(DocumentHistoryState {
            versions,
            current_version_id,
            can_undo,
            can_redo,
            redo_count,
            undo_target_version_id,
            redo_target_version_id,
        })
    }

    /// Walks one logical step backward along the parent version chain without deleting history.
    pub fn undo_document(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
    ) -> Result<UndoRedoResult, ApplicationError> {
        let _lease = self
            .lifecycle
            .acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let Some(live) = self
            .lifecycle
            .doc_reads
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::NotFound {
                code: "DOC_NOT_FOUND",
                message: format!("document '{document_id}' not found"),
            });
        };
        let live_fp = fingerprint_topology(&live)?;
        if live.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: live.document_revision,
                expected_fingerprint: live_fp.clone(),
                actual_fingerprint: live_fp,
            });
        }

        let cursor_opt = self
            .lifecycle
            .history_cursor
            .get_history_cursor(document_id)
            .map_err(ApplicationError::Port)?;
        let versions = self
            .lifecycle
            .versions
            .list_versions(document_id)
            .map_err(ApplicationError::Port)?;
        let current_version_id = match &cursor_opt {
            Some(c) => c.current_version_id.clone(),
            None => versions.first().map(|v| v.version_id.clone()),
        }
        .ok_or_else(|| ApplicationError::Conflict {
            code: "APP_CANNOT_UNDO",
            message: "no version history available to undo".to_string(),
        })?;

        let target_version_id = versions
            .iter()
            .find(|v| v.version_id == current_version_id)
            .and_then(|v| v.parent_version_id.clone())
            .ok_or_else(|| ApplicationError::Conflict {
                code: "APP_CANNOT_UNDO",
                message: "already at the initial version; cannot undo further".to_string(),
            })?;

        let Some(target_snapshot) = self
            .lifecycle
            .versions
            .get_version_snapshot(document_id, &target_version_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "version '{target_version_id}' not found for document '{document_id}'"
            ))));
        };
        let target_version_revision = target_snapshot.meta.document_revision;

        let token_id = self.enforce_undo_redo_approval(UndoRedoApprovalRequest {
            audit_action: "undo_document",
            document_id,
            target_version_id: &target_version_id,
            target_version_revision,
            expected_revision,
            live_fp: &live_fp,
            actor,
            approval_token,
            verifier,
            now_epoch_secs,
        })?;

        let mut next_doc = target_snapshot.document;
        next_doc.meta.id = document_id.to_string();
        next_doc.document_revision = expected_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);

        let mut redo_stack = cursor_opt.map(|c| c.redo_stack).unwrap_or_default();
        redo_stack.insert(0, current_version_id.clone());
        let mut next_cursor = DocumentHistoryCursor {
            document_id: document_id.to_string(),
            current_version_id: Some(target_version_id.clone()),
            redo_stack,
        };
        next_cursor.clamp_redo_stack();

        let audit_event = AuditEventRecord {
            event_id: self.lifecycle.next_audit_event_id("undo_document")?,
            document_id: Some(document_id.to_string()),
            actor: actor.audit_label(),
            action: "undo_document".to_string(),
            status: "succeeded".to_string(),
            details_redacted: serde_json::json!({
                "from_version_id": current_version_id,
                "to_version_id": target_version_id,
                "target_version_revision": target_version_revision,
                "new_revision": next_doc.document_revision,
                "redo_count": next_cursor.redo_stack.len(),
                "approval_verified": true,
                "token_id": token_id
            }),
            created_at_epoch_secs: now_epoch_secs,
        };
        let summary = self
            .lifecycle
            .history_cursor
            .apply_history_cursor_transition_atomic(
                &next_doc,
                expected_revision,
                &next_cursor,
                &audit_event,
                now_epoch_secs,
            )
            .map_err(ApplicationError::Port)?;
        let history = self.get_history_state(document_id)?;

        Ok(UndoRedoResult {
            document: next_doc,
            summary,
            target_version_id,
            target_version_revision,
            history,
        })
    }

    /// Walks one logical step forward along the persistent redo stack.
    pub fn redo_document(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
    ) -> Result<UndoRedoResult, ApplicationError> {
        let _lease = self
            .lifecycle
            .acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let Some(live) = self
            .lifecycle
            .doc_reads
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::NotFound {
                code: "DOC_NOT_FOUND",
                message: format!("document '{document_id}' not found"),
            });
        };
        let live_fp = fingerprint_topology(&live)?;
        if live.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: live.document_revision,
                expected_fingerprint: live_fp.clone(),
                actual_fingerprint: live_fp,
            });
        }

        let cursor_opt = self
            .lifecycle
            .history_cursor
            .get_history_cursor(document_id)
            .map_err(ApplicationError::Port)?;
        let from_version_id = cursor_opt
            .as_ref()
            .and_then(|c| c.current_version_id.clone());
        let mut redo_stack = cursor_opt.map(|c| c.redo_stack).unwrap_or_default();
        if redo_stack.is_empty() {
            return Err(ApplicationError::Conflict {
                code: "APP_CANNOT_REDO",
                message: "redo stack is empty; nothing to redo".to_string(),
            });
        }
        let target_version_id = redo_stack.remove(0);

        let Some(target_snapshot) = self
            .lifecycle
            .versions
            .get_version_snapshot(document_id, &target_version_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "version '{target_version_id}' not found for document '{document_id}'"
            ))));
        };
        let target_version_revision = target_snapshot.meta.document_revision;

        let token_id = self.enforce_undo_redo_approval(UndoRedoApprovalRequest {
            audit_action: "redo_document",
            document_id,
            target_version_id: &target_version_id,
            target_version_revision,
            expected_revision,
            live_fp: &live_fp,
            actor,
            approval_token,
            verifier,
            now_epoch_secs,
        })?;

        let mut next_doc = target_snapshot.document;
        next_doc.meta.id = document_id.to_string();
        next_doc.document_revision = expected_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);

        let mut next_cursor = DocumentHistoryCursor {
            document_id: document_id.to_string(),
            current_version_id: Some(target_version_id.clone()),
            redo_stack,
        };
        next_cursor.clamp_redo_stack();

        let audit_event = AuditEventRecord {
            event_id: self.lifecycle.next_audit_event_id("redo_document")?,
            document_id: Some(document_id.to_string()),
            actor: actor.audit_label(),
            action: "redo_document".to_string(),
            status: "succeeded".to_string(),
            details_redacted: serde_json::json!({
                "from_version_id": from_version_id,
                "to_version_id": target_version_id,
                "target_version_revision": target_version_revision,
                "new_revision": next_doc.document_revision,
                "redo_count": next_cursor.redo_stack.len(),
                "approval_verified": true,
                "token_id": token_id
            }),
            created_at_epoch_secs: now_epoch_secs,
        };
        let summary = self
            .lifecycle
            .history_cursor
            .apply_history_cursor_transition_atomic(
                &next_doc,
                expected_revision,
                &next_cursor,
                &audit_event,
                now_epoch_secs,
            )
            .map_err(ApplicationError::Port)?;
        let history = self.get_history_state(document_id)?;

        Ok(UndoRedoResult {
            document: next_doc,
            summary,
            target_version_id,
            target_version_revision,
            history,
        })
    }

    fn enforce_undo_redo_approval(
        &self,
        req: UndoRedoApprovalRequest<'_>,
    ) -> Result<String, ApplicationError> {
        let decision = self.lifecycle.policy.evaluate_approval(
            req.actor,
            &ProposedAction::RestoreVersion {
                document_id: req.document_id.to_string(),
                target_version: req.target_version_revision,
            },
        );
        if decision.is_denied() {
            return Err(ApplicationError::ApprovalRejected {
                reason: format!(
                    "policy denied {} to version '{}'",
                    req.audit_action, req.target_version_id
                ),
            });
        }

        if let Some(tok) = req.approval_token {
            req.verifier
                .verify_and_consume(&VerifyApprovalTokenRequest {
                    token: tok,
                    expected_proposal_id: req.target_version_id,
                    expected_action: ApprovalAction::RestoreVersion,
                    expected_actor: req.actor,
                    expected_doc_id: req.document_id,
                    expected_revision: req.expected_revision,
                    expected_fingerprint: req.live_fp,
                    now_epoch_secs: req.now_epoch_secs,
                })
                .map_err(|err| ApplicationError::ApprovalRejected {
                    reason: err.message,
                })?;
            return Ok(tok.token_id.clone());
        }

        if matches!(
            req.actor,
            ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant | ApprovalActor::System
        ) {
            return Err(ApplicationError::ApprovalRejected {
                reason: format!(
                    "policy denied {} without explicit human approval token",
                    req.audit_action
                ),
            });
        }

        let nonce = hex::encode(self.lifecycle.entropy.random_nonce_128()?);
        let token = ApprovalTokenService::issue_signed_action_token_req(
            IssueActionTokenRequest {
                proposal_id: req.target_version_id,
                action: ApprovalAction::RestoreVersion,
                actor: req.actor.clone(),
                document_id: req.document_id,
                expected_revision: req.expected_revision,
                topology_fingerprint: req.live_fp,
                now_epoch_secs: req.now_epoch_secs,
                ttl_secs: 300,
                nonce,
            },
            req.verifier,
        )?;
        req.verifier
            .verify_and_consume(&VerifyApprovalTokenRequest {
                token: &token,
                expected_proposal_id: req.target_version_id,
                expected_action: ApprovalAction::RestoreVersion,
                expected_actor: req.actor,
                expected_doc_id: req.document_id,
                expected_revision: req.expected_revision,
                expected_fingerprint: req.live_fp,
                now_epoch_secs: req.now_epoch_secs,
            })
            .map_err(|err| ApplicationError::ApprovalRejected {
                reason: err.message,
            })?;
        Ok(token.token_id)
    }
}
