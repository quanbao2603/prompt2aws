//! Runtime run & human-in-the-loop MCP proposal approval lifecycle service (`P0-2`, `P0-3`, `P1-3`).
//!
//! Unifies MCP proposal decision (Web UI / CLI) and human-approved MCP commit:
//! - Always re-validates `proposed_doc` against the live `CatalogService` snapshot.
//! - Verifies HMAC approval tokens via `ApprovalTokenVerifierPort`.
//! - Executes CAS `save_document` FIRST before marking `committed` and propagates errors.
//! - Pure & 100% `wasm32-unknown-unknown` clean.

use std::sync::Arc;

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, AuditLogPort,
    DocumentRepository, PolicyPort, ProposedAction, RuntimeRunRecord, RuntimeRunRepository,
    RuntimeRunSyncSummary, VersionRepository,
};
use p2a_schema::{canonicalize_document, ArchitectureDocument};

use crate::catalog_service::CatalogService;
use crate::runtime_run_preview::{build_mcp_proposal_preview, build_mcp_proposals_inbox};
pub use crate::runtime_run_preview::{McpProposalInboxItem, McpProposalPreviewBundle};
use crate::runtime_run_types::{
    extract_and_validate_proposed_doc, extract_diff_flags, extract_patch_summary,
    load_and_check_edit_gate, load_mcp_proposal_run, resolve_decision_token, ApproveCommitCtx,
    DecisionMeta, DecisionTokenContext,
};
pub use crate::runtime_run_types::{
    CommitHumanApprovedProposalRequest, DecideMcpProposalRequest, McpProposalCommittedOutcome,
    McpProposalDecision, McpProposalDecisionOutcome, MCP_PROPOSAL_RUN_KIND,
};
use crate::workspace_service::{AtomicCommitSpec, WorkspaceDocumentService};
use crate::ApplicationError;

/// Application service owning `RuntimeRunRepository` and the unified MCP approval lifecycle.
pub struct RuntimeRunService {
    pub(crate) runs: Arc<dyn RuntimeRunRepository>,
    pub(crate) docs: Arc<dyn DocumentRepository>,
    pub(crate) versions: Arc<dyn VersionRepository>,
    pub(crate) audit: Arc<dyn AuditLogPort>,
    pub(crate) policy: Arc<dyn PolicyPort>,
    pub(crate) verifier: Arc<dyn ApprovalTokenVerifierPort>,
    pub(crate) catalog: Arc<CatalogService>,
}

impl std::fmt::Debug for RuntimeRunService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeRunService").finish()
    }
}

impl RuntimeRunService {
    pub fn new(
        runs: Arc<dyn RuntimeRunRepository>,
        docs: Arc<dyn DocumentRepository>,
        versions: Arc<dyn VersionRepository>,
        audit: Arc<dyn AuditLogPort>,
        policy: Arc<dyn PolicyPort>,
        verifier: Arc<dyn ApprovalTokenVerifierPort>,
        catalog: Arc<CatalogService>,
    ) -> Self {
        Self {
            runs,
            docs,
            versions,
            audit,
            policy,
            verifier,
            catalog,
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
        self.runs.save_run(run).map_err(ApplicationError::Port)
    }

    pub fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, ApplicationError> {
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
        build_mcp_proposals_inbox(self.runs.as_ref(), document_id, now_epoch_secs, limit)
    }

    pub fn preview_mcp_proposal(
        &self,
        document_id: &str,
        proposal_id: &str,
        now_epoch_secs: u64,
    ) -> Result<McpProposalPreviewBundle, ApplicationError> {
        build_mcp_proposal_preview(
            self.runs.as_ref(),
            &self.catalog,
            document_id,
            proposal_id,
            now_epoch_secs,
        )
    }

    pub fn list_pending_mcp_proposals(
        &self,
        document_id: &str,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, ApplicationError> {
        let _ = self.runs.purge_expired_runs(now_epoch_secs);
        let runs = self
            .runs
            .list_runs(document_id, Some(MCP_PROPOSAL_RUN_KIND), limit)?;
        Ok(runs
            .into_iter()
            .filter(|r| r.status == "pending_approval")
            .collect())
    }

    /// Unified human decision flow (`reject`, `mark_approved`, or `approve_and_commit`).
    pub fn decide_mcp_proposal(
        &self,
        req: DecideMcpProposalRequest,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let mut run =
            load_mcp_proposal_run(self.runs.as_ref(), &req.proposal_id, &req.document_id)?;
        let status_valid = match req.decision {
            McpProposalDecision::MarkApproved { .. } => run.status == "pending_approval",
            McpProposalDecision::Reject | McpProposalDecision::ApproveAndCommit { .. } => {
                run.status == "pending_approval" || run.status == "approved_by_human"
            }
        };
        if !status_valid {
            return Err(ApplicationError::Conflict {
                code: "PROPOSAL_ALREADY_DECIDED",
                message: format!("proposal already decided (status='{}')", run.status),
            });
        }
        if run.status == "expired"
            || run
                .expires_at_epoch_secs
                .is_some_and(|exp| req.now_epoch_secs >= exp)
        {
            return Err(ApplicationError::InvalidInput {
                code: "PROPOSAL_EXPIRED",
                message: "MCP proposal expired".to_string(),
            });
        }

        if matches!(req.decision, McpProposalDecision::Reject) {
            run.status = "rejected".to_string();
            self.runs.save_run(&run)?;
            return Ok(McpProposalDecisionOutcome::Rejected {
                proposal_id: req.proposal_id,
            });
        }

        let meta = DecisionMeta {
            document_id: &req.document_id,
            proposal_id: &req.proposal_id,
            reviewer_actor: &req.reviewer_actor,
            now_epoch_secs: req.now_epoch_secs,
        };
        let ws = self.workspace();
        let (live_doc, live_fp) =
            load_and_check_edit_gate(&ws, meta.document_id, &run, req.expected_document_revision)?;
        let next_doc = extract_and_validate_proposed_doc(&self.catalog, &run)?;

        match req.decision {
            McpProposalDecision::MarkApproved { nonce } => self.mark_proposal_approved(
                &mut run,
                &meta,
                live_doc.document_revision,
                &live_fp,
                nonce,
            ),
            McpProposalDecision::ApproveAndCommit {
                approval_token,
                fallback_nonce,
            } => self.approve_and_commit_proposal(
                ApproveCommitCtx {
                    ws: &ws,
                    run: &run,
                    meta: &meta,
                    live_doc: &live_doc,
                    live_fp: &live_fp,
                },
                next_doc,
                approval_token.map(|t| *t),
                fallback_nonce,
            ),
            McpProposalDecision::Reject => Ok(McpProposalDecisionOutcome::Rejected {
                proposal_id: req.proposal_id,
            }),
        }
    }

    /// Commits a human-approved MCP proposal (`status == "approved_by_human"`), rejecting
    /// self-approval on `pending_approval` and replay on `committed`/`rejected`.
    pub fn commit_human_approved_proposal(
        &self,
        req: CommitHumanApprovedProposalRequest,
    ) -> Result<McpProposalCommittedOutcome, ApplicationError> {
        let run = load_mcp_proposal_run(self.runs.as_ref(), &req.proposal_id, &req.document_id)?;
        let (summary_text, token) = self.verify_approved_proposal_run(&run, &req)?;

        let ws = self.workspace();
        let (live_doc, live_fp) = load_and_check_edit_gate(
            &ws,
            &req.document_id,
            &run,
            Some(req.expected_document_revision),
        )?;
        let mut next_doc = extract_and_validate_proposed_doc(&self.catalog, &run)?;

        self.verifier
            .verify_and_consume(
                &token,
                &req.proposal_id,
                ApprovalAction::CommitAiProposal,
                &req.actor,
                &req.document_id,
                req.expected_document_revision,
                &live_fp,
                req.now_epoch_secs,
            )
            .map_err(|err| ApplicationError::ApprovalRejected {
                reason: err.message,
            })?;

        next_doc.document_revision = live_doc.document_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);
        let (summary, version) = ws.commit_document_atomic_with_run_cas(AtomicCommitSpec {
            expected_revision: Some(live_doc.document_revision),
            document: &next_doc,
            actor: &req.actor,
            summary: &summary_text,
            parent_version_id: None,
            audit_action: "commit_mcp_proposal",
            audit_details: serde_json::json!({
                "proposal_id": req.proposal_id,
                "approval_token_id": token.token_id,
                "document_revision": next_doc.document_revision,
                "summary": summary_text
            }),
            run_cas: Some((
                &req.proposal_id,
                "approved_by_human",
                "committed",
                req.now_epoch_secs,
            )),
            now_epoch_secs: req.now_epoch_secs,
        })?;

        Ok(McpProposalCommittedOutcome {
            proposal_id: req.proposal_id,
            document: next_doc,
            summary,
            version,
            approval_token_id: token.token_id,
        })
    }

    fn mark_proposal_approved(
        &self,
        run: &mut RuntimeRunRecord,
        meta: &DecisionMeta<'_>,
        live_revision: u64,
        live_fp: &str,
        nonce: String,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let bound_actor = run
            .artifact
            .get("approval_binding")
            .and_then(|v| v.get("actor"))
            .cloned()
            .and_then(|v| serde_json::from_value::<ApprovalActor>(v).ok())
            .unwrap_or_else(|| meta.reviewer_actor.clone());
        let signed_token = WorkspaceDocumentService::issue_signed_action_token(
            meta.proposal_id,
            ApprovalAction::CommitAiProposal,
            bound_actor,
            meta.document_id,
            live_revision,
            live_fp,
            meta.now_epoch_secs,
            900,
            nonce,
            self.verifier.as_ref(),
        )?;
        if let Some(obj) = run.artifact.as_object_mut() {
            let tok_val = serde_json::to_value(&signed_token).map_err(|e| {
                ApplicationError::InvalidInput {
                    code: "SERIALIZE_ERROR",
                    message: e.to_string(),
                }
            })?;
            obj.insert("approval_binding".to_string(), tok_val);
            obj.insert(
                "approved_by".to_string(),
                serde_json::Value::String(meta.reviewer_actor.audit_label()),
            );
            obj.insert(
                "approved_at_epoch_secs".to_string(),
                serde_json::Value::Number(meta.now_epoch_secs.into()),
            );
        }
        run.status = "approved_by_human".to_string();
        self.runs.save_run(run)?;
        Ok(McpProposalDecisionOutcome::MarkedApproved {
            proposal_id: meta.proposal_id.to_string(),
            approval_token_id: signed_token.token_id,
        })
    }

    fn approve_and_commit_proposal(
        &self,
        ctx: ApproveCommitCtx<'_>,
        mut next_doc: ArchitectureDocument,
        supplied_token: Option<ApprovalToken>,
        fallback_nonce: Option<String>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let token = resolve_decision_token(DecisionTokenContext {
            verifier: self.verifier.as_ref(),
            supplied: supplied_token,
            fallback_nonce,
            run: ctx.run,
            proposal_id: ctx.meta.proposal_id,
            reviewer_actor: ctx.meta.reviewer_actor,
            document_id: ctx.meta.document_id,
            revision: ctx.live_doc.document_revision,
            live_fp: ctx.live_fp,
            now_epoch_secs: ctx.meta.now_epoch_secs,
        })?;
        let expected_actor = token.actor.clone();
        self.verifier
            .verify_and_consume(
                &token,
                ctx.meta.proposal_id,
                ApprovalAction::CommitAiProposal,
                &expected_actor,
                ctx.meta.document_id,
                ctx.live_doc.document_revision,
                ctx.live_fp,
                ctx.meta.now_epoch_secs,
            )
            .map_err(|err| ApplicationError::ApprovalRejected {
                reason: err.message,
            })?;

        let summary_text = extract_patch_summary(ctx.run, "Approved MCP proposal from Web Canvas");
        next_doc.document_revision = ctx.live_doc.document_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);
        let (summary, version) = ctx
            .ws
            .commit_document_atomic_with_run_cas(AtomicCommitSpec {
                expected_revision: Some(ctx.live_doc.document_revision),
                document: &next_doc,
                actor: ctx.meta.reviewer_actor,
                summary: &summary_text,
                parent_version_id: None,
                audit_action: "commit_mcp_proposal",
                audit_details: serde_json::json!({
                    "proposal_id": ctx.meta.proposal_id,
                    "approval_token_id": token.token_id,
                    "document_revision": next_doc.document_revision,
                    "summary": summary_text
                }),
                run_cas: Some((
                    ctx.meta.proposal_id,
                    &ctx.run.status,
                    "committed",
                    ctx.meta.now_epoch_secs,
                )),
                now_epoch_secs: ctx.meta.now_epoch_secs,
            })?;

        Ok(McpProposalDecisionOutcome::Committed(Box::new(
            McpProposalCommittedOutcome {
                proposal_id: ctx.meta.proposal_id.to_string(),
                document: next_doc,
                summary,
                version,
                approval_token_id: token.token_id,
            },
        )))
    }

    fn verify_approved_proposal_run(
        &self,
        run: &RuntimeRunRecord,
        req: &CommitHumanApprovedProposalRequest,
    ) -> Result<(String, ApprovalToken), ApplicationError> {
        if run.status == "pending_approval" {
            return Err(ApplicationError::ApprovalRejected {
                reason: "proposal is pending_approval and requires explicit human approval via Local Web UI or CLI before MCP commit (self-approval is forbidden)".to_string(),
            });
        }
        if run.status != "approved_by_human" {
            return Err(ApplicationError::ApprovalRejected {
                reason: format!(
                    "approval token already consumed or rejected (status='{}'; replay rejected)",
                    run.status
                ),
            });
        }
        if run
            .expires_at_epoch_secs
            .is_some_and(|exp| req.now_epoch_secs >= exp)
        {
            return Err(ApplicationError::ApprovalRejected {
                reason: "proposal approval token has expired".to_string(),
            });
        }

        let summary_text = extract_patch_summary(run, "Committed human-approved MCP proposal");
        let (has_destructive_deletes, affected_elements) = extract_diff_flags(run);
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

        let raw_tok = run
            .artifact
            .get("approval_binding")
            .cloned()
            .ok_or_else(|| ApplicationError::InvalidInput {
                code: "CORRUPT_PROPOSAL",
                message: "missing approval_binding in persisted MCP proposal".to_string(),
            })?;
        let token: ApprovalToken =
            serde_json::from_value(raw_tok).map_err(|e| ApplicationError::InvalidInput {
                code: "CORRUPT_PROPOSAL",
                message: format!("invalid approval_binding in persisted MCP proposal: {e}"),
            })?;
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

    pub(crate) fn workspace(&self) -> WorkspaceDocumentService<'_> {
        let (d, v, a, p) = (&self.docs, &self.versions, &self.audit, &self.policy);
        WorkspaceDocumentService::new(d.as_ref(), v.as_ref(), a.as_ref(), p.as_ref())
    }
}
