//! Human-approved MCP proposal execution and terminal receipt context queries (`MCP-1`, `MCP-3`, `ADR-013`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, AuditLogPort, DocumentReadPort,
    DocumentWritePort, EntropySourcePort, HistoryCursorPort, PolicyPort, ProposalLifecyclePort,
    ProposalRecord, ProposedAction, RunCasSpec, RuntimeRunStore, VerifyApprovalTokenRequest,
    VersionSnapshotPort, WorkspaceLeaseGuard, WorkspaceLeasePort, DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};
use p2a_schema::{canonicalize_document, fingerprint_topology};

use super::handoff_helpers::{
    check_approved_proposal_status, committed_proposal_context_json,
    extract_and_validate_proposed_doc, extract_diff_flags, extract_patch_summary,
    extract_proposal_approval_token, is_create_only_proposal, load_and_check_edit_gate,
    load_proposal_for_decision, parse_approval_actor_value, resolve_action_for_doc_candidate,
};
use super::kind_handlers::default_proposal_kind_registry;
use super::proposal_dtos::{
    CommitHumanApprovedProposalRequest, McpProposalCommittedOutcome, MCP_RESTORE_REQUEST_RUN_KIND,
};
use super::token_helpers::build_terminal_receipt;
use crate::catalog_service::CatalogService;
use crate::workspace_policy::audit_trail::AuditSequenceCounter;
use crate::workspace_service::{
    DocumentLifecycleService, RestoreVersionResult, RestoreVersionV6CasRequest,
    VersionHistoryService,
};
use crate::ApplicationError;

/// Single-responsibility service dispatching typed proposals and executing pre-approved
/// MCP commits/restores under single-owner workspace leases.
#[derive(Clone)]
pub struct ProposalDispatchService {
    pub(crate) run_store: Arc<dyn RuntimeRunStore>,
    pub(crate) proposal_lifecycle: Arc<dyn ProposalLifecyclePort>,
    pub(crate) doc_reads: Arc<dyn DocumentReadPort>,
    pub(crate) doc_writes: Arc<dyn DocumentWritePort>,
    pub(crate) history_cursor: Arc<dyn HistoryCursorPort>,
    pub(crate) versions: Arc<dyn VersionSnapshotPort>,
    pub(crate) audit: Arc<dyn AuditLogPort>,
    pub(crate) policy: Arc<dyn PolicyPort>,
    pub(crate) verifier: Arc<dyn ApprovalTokenVerifierPort>,
    pub(crate) catalog: Arc<CatalogService>,
    pub(crate) entropy: Arc<dyn EntropySourcePort>,
    pub(crate) audit_seq: Arc<AuditSequenceCounter>,
    pub(crate) workspace_lease: Option<Arc<dyn WorkspaceLeasePort>>,
}

impl std::fmt::Debug for ProposalDispatchService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProposalDispatchService").finish()
    }
}

impl ProposalDispatchService {
    pub fn from_config(cfg: super::config::ProposalServiceConfig) -> Self {
        Self {
            run_store: cfg.run_store,
            proposal_lifecycle: cfg.proposal_lifecycle,
            doc_reads: cfg.doc_reads,
            doc_writes: cfg.doc_writes,
            history_cursor: cfg.history_cursor,
            versions: cfg.versions,
            audit: cfg.audit,
            policy: cfg.policy,
            verifier: cfg.verifier,
            catalog: cfg.catalog,
            entropy: cfg.entropy,
            audit_seq: cfg.audit_seq,
            workspace_lease: cfg.workspace_lease,
        }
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

    fn lifecycle(&self) -> DocumentLifecycleService<'_> {
        DocumentLifecycleService::new(
            self.doc_reads.as_ref(),
            self.doc_writes.as_ref(),
            self.history_cursor.as_ref(),
            self.versions.as_ref(),
            self.audit.as_ref(),
            self.policy.as_ref(),
            self.entropy.as_ref(),
        )
        .with_audit_counter(Arc::clone(&self.audit_seq))
    }

    /// Commits a human-approved MCP proposal (`status == "approved_by_human"`), rejecting
    /// self-approval on `pending_approval` and distinguishing `committed` vs `rejected`.
    pub fn commit_human_approved_proposal(
        &self,
        req: CommitHumanApprovedProposalRequest,
    ) -> Result<McpProposalCommittedOutcome, ApplicationError> {
        let _lease = self.acquire_write_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        let run = load_proposal_for_decision(
            self.proposal_lifecycle.as_ref(),
            &req.proposal_id,
            Some(&req.document_id),
        )?;
        let Some(handler) = default_proposal_kind_registry().get(&run.kind) else {
            return Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_PROPOSAL_KIND",
                message: format!(
                    "commit_human_approved_proposal supports mcp_proposal/long_spec_preview, got '{}'",
                    run.kind
                ),
            });
        };
        if !handler.supports_human_approved_doc_commit() {
            return Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_PROPOSAL_KIND",
                message: format!(
                    "commit_human_approved_proposal supports mcp_proposal/long_spec_preview, got '{}'",
                    run.kind
                ),
            });
        }
        let (summary_text, token) = self.verify_approved_proposal_run(&run, &req)?;

        let lifecycle = self.lifecycle();
        let create_only = is_create_only_proposal(&run, handler.supports_create_only_at_rev_zero());
        let (live_rev, live_fp, expected_cas_rev) = if create_only {
            if req.expected_document_revision != 0 {
                return Err(ApplicationError::EditGateConflict {
                    expected_revision: req.expected_document_revision,
                    actual_revision: 0,
                    expected_fingerprint: run.fingerprint.clone(),
                    actual_fingerprint: run.fingerprint.clone(),
                });
            }
            if lifecycle.open_document(&req.document_id)?.is_some() {
                return Err(ApplicationError::Conflict {
                    code: "DOC_ALREADY_EXISTS",
                    message: format!("document '{}' already exists", req.document_id),
                });
            }
            (0u64, run.fingerprint.clone(), None)
        } else {
            let (live_doc, fp) = load_and_check_edit_gate(
                self.doc_reads.as_ref(),
                &req.document_id,
                &run,
                Some(req.expected_document_revision),
            )?;
            (
                live_doc.document_revision,
                fp,
                Some(live_doc.document_revision),
            )
        };

        let mut next_doc = extract_and_validate_proposed_doc(&self.catalog, &run)?;
        let action = resolve_action_for_doc_candidate(&run, create_only);
        self.verifier
            .verify_and_consume(&VerifyApprovalTokenRequest {
                token: &token,
                expected_proposal_id: &req.proposal_id,
                expected_action: action,
                expected_actor: &req.actor,
                expected_doc_id: &req.document_id,
                expected_revision: req.expected_document_revision,
                expected_fingerprint: &live_fp,
                now_epoch_secs: req.now_epoch_secs,
            })
            .map_err(|err| ApplicationError::ApprovalRejected {
                reason: err.message,
            })?;

        next_doc.meta.id = req.document_id.clone();
        next_doc.document_revision = if create_only {
            0
        } else {
            live_rev.saturating_add(1)
        };
        let next_doc = canonicalize_document(&next_doc);
        let new_fp = fingerprint_topology(&next_doc)?;
        let reviewer = run
            .artifact
            .get("approved_by")
            .and_then(parse_approval_actor_value);
        let receipt = build_terminal_receipt(
            &run,
            "committed",
            reviewer.as_ref(),
            Some(&req.actor),
            summary_text.clone(),
            serde_json::json!({
                "document_id": next_doc.meta.id,
                "document_revision": next_doc.document_revision,
                "topology_fingerprint": new_fp,
            }),
            req.now_epoch_secs,
        );
        let (summary, version) = lifecycle.commit_document_atomic_with_v6_run_cas(
            crate::workspace_service::AtomicCommitSpec {
                expected_revision: expected_cas_rev,
                document: &next_doc,
                actor: &req.actor,
                summary: &summary_text,
                parent_version_id: None,
                audit_action: "commit_mcp_proposal",
                audit_details: serde_json::json!({
                    "proposal_id": req.proposal_id,
                    "document_revision": next_doc.document_revision,
                    "summary": summary_text
                }),
                run_cas: None,
                now_epoch_secs: req.now_epoch_secs,
            },
            RunCasSpec {
                run_id: &req.proposal_id,
                expected_status: "approved_by_human",
                expected_state_revision: run.state_revision,
                new_status: "committed",
                now_epoch_secs: req.now_epoch_secs,
                terminal_receipt: Some(&receipt),
            },
        )?;

        Ok(McpProposalCommittedOutcome {
            proposal_id: req.proposal_id,
            document: next_doc,
            summary,
            version,
            approval_token_id: token.token_id,
        })
    }

    /// Executes an `approved_by_human` `mcp_restore_request` looked up by `proposal_id`
    /// without requiring the caller to supply `approval_token_id` (`M-P1-2` `--mark-only`).
    /// Strictly refuses `pending_approval` (Zero Self-Approval).
    pub fn execute_approved_restore_by_proposal(
        &self,
        document_id: &str,
        proposal_id: &str,
        expected_document_revision: u64,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<RestoreVersionResult, ApplicationError> {
        let lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let run = load_proposal_for_decision(
            self.proposal_lifecycle.as_ref(),
            proposal_id,
            Some(document_id),
        )?;
        if !default_proposal_kind_registry()
            .get(&run.kind)
            .is_some_and(|h| h.supports_human_approved_restore_exec())
        {
            return Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_PROPOSAL_KIND",
                message: format!(
                    "expected '{MCP_RESTORE_REQUEST_RUN_KIND}' proposal, got '{}'",
                    run.kind
                ),
            });
        }
        check_approved_proposal_status(
            self.proposal_lifecycle.as_ref(),
            self.doc_reads.as_ref(),
            &run,
            document_id,
            now_epoch_secs,
        )?;
        let version_id = run
            .artifact
            .get("version_id")
            .or_else(|| run.artifact.get("target_version_id"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApplicationError::InvalidInput {
                code: "CORRUPT_PROPOSAL",
                message: "missing version_id in persisted mcp_restore_request".to_string(),
            })?;
        let token = extract_proposal_approval_token(&run)?;
        let reviewer = run
            .artifact
            .get("approved_by")
            .and_then(parse_approval_actor_value);
        let receipt = build_terminal_receipt(
            &run,
            "committed",
            reviewer.as_ref(),
            Some(actor),
            format!("Restored snapshot '{version_id}'"),
            serde_json::json!({
                "document_id": document_id,
                "restored_from_version_id": version_id,
            }),
            now_epoch_secs,
        );
        let lifecycle = self.lifecycle();
        VersionHistoryService::new(lifecycle).restore_version_with_v6_cas_inner(
            RestoreVersionV6CasRequest {
                document_id,
                version_id,
                expected_revision: expected_document_revision,
                actor,
                approval_token: &token,
                verifier: self.verifier.as_ref(),
                now_epoch_secs,
                run_cas: Some(RunCasSpec {
                    run_id: &run.run_id,
                    expected_status: "approved_by_human",
                    expected_state_revision: run.state_revision,
                    new_status: "committed",
                    now_epoch_secs,
                    terminal_receipt: Some(&receipt),
                }),
                proposal_run_id: Some(&run.run_id),
            },
            lease.as_ref(),
        )
    }

    /// Returns redacted terminal receipt and live document revision/fingerprint context for `M-P1-2`.
    pub fn committed_proposal_context(
        &self,
        proposal_id: &str,
        document_id: &str,
    ) -> serde_json::Value {
        committed_proposal_context_json(
            self.proposal_lifecycle.as_ref(),
            self.doc_reads.as_ref(),
            proposal_id,
            document_id,
        )
    }

    fn verify_approved_proposal_run(
        &self,
        run: &ProposalRecord,
        req: &CommitHumanApprovedProposalRequest,
    ) -> Result<(String, ApprovalToken), ApplicationError> {
        check_approved_proposal_status(
            self.proposal_lifecycle.as_ref(),
            self.doc_reads.as_ref(),
            run,
            &req.document_id,
            req.now_epoch_secs,
        )?;
        let summary_text =
            extract_patch_summary(&run.artifact, "Committed human-approved proposal");
        let (has_destructive_deletes, affected_elements) = extract_diff_flags(&run.artifact);
        if self
            .policy
            .evaluate_approval(
                &req.actor,
                &ProposedAction::CommitAiProposal {
                    has_destructive_deletes,
                    affected_elements,
                    summary: summary_text.clone(),
                },
            )
            .is_denied()
        {
            return Err(ApplicationError::ApprovalRejected {
                reason: "policy denied commit for this actor".to_string(),
            });
        }
        let token = extract_proposal_approval_token(run)?;
        if let Some(provided_id) = req.approval_token_id.as_deref() {
            if provided_id != token.token_id {
                return Err(ApplicationError::ApprovalRejected {
                    reason: "approval_token_id does not match the human-approved proposal token"
                        .to_string(),
                });
            }
        }
        Ok((summary_text, token))
    }
}
