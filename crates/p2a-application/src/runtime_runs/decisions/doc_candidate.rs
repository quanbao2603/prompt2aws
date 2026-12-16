//! Document-candidate proposal decision execution (`mcp_proposal` and `long_spec_preview`).

use p2a_ports::{ApprovalAction, ProposalRecord, RunCasSpec, VerifyApprovalTokenRequest};
use p2a_schema::{canonicalize_document, fingerprint_topology};

use super::cas_transitions::MarkApprovedCasRequest;
use super::decision_service::ProposalDecisionService;
use super::handoff_helpers::{
    extract_and_validate_proposed_doc, extract_patch_summary, load_and_check_edit_gate,
};
use super::token_helpers::{
    build_terminal_receipt, resolve_decision_token, DecisionMeta, DecisionTokenContext,
};
use crate::runtime_runs::kind_registry::ProposalKindRegistry;
use crate::runtime_runs::proposal_dtos::{
    McpProposalCommittedOutcome, McpProposalDecision, McpProposalDecisionOutcome,
};
use crate::workspace_service::{AtomicCommitSpec, DocumentLifecycleService};
use crate::ApplicationError;

impl ProposalDecisionService {
    pub(in crate::runtime_runs) fn decide_doc_candidate_kind(
        &self,
        lifecycle: &DocumentLifecycleService<'_>,
        run: &ProposalRecord,
        meta: &DecisionMeta<'_>,
        expected_doc_rev: Option<u64>,
        decision: McpProposalDecision,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let create_only = is_create_only_proposal(run)?;
        let (live_rev, live_fp, expected_cas_rev) = if create_only {
            if let Some(exp) = expected_doc_rev {
                if exp != 0 {
                    return Err(ApplicationError::EditGateConflict {
                        expected_revision: exp,
                        actual_revision: 0,
                        expected_fingerprint: run.fingerprint.clone(),
                        actual_fingerprint: run.fingerprint.clone(),
                    });
                }
            }
            if lifecycle.open_document(meta.document_id)?.is_some() {
                return Err(ApplicationError::Conflict {
                    code: "DOC_ALREADY_EXISTS",
                    message: format!("document '{}' already exists", meta.document_id),
                });
            }
            (0u64, run.fingerprint.clone(), None)
        } else {
            let (live_doc, fp) = load_and_check_edit_gate(
                self.doc_reads.as_ref(),
                meta.document_id,
                run,
                expected_doc_rev,
            )?;
            (
                live_doc.document_revision,
                fp,
                Some(live_doc.document_revision),
            )
        };

        let mut next_doc = extract_and_validate_proposed_doc(&self.catalog, run)?;
        let action = resolve_action_for_doc_candidate(run, create_only);

        match decision {
            McpProposalDecision::MarkApproved { nonce } => {
                self.mark_proposal_approved_cas(MarkApprovedCasRequest {
                    run,
                    meta,
                    action,
                    binding_proposal_id: meta.proposal_id,
                    live_revision: live_rev,
                    live_fp: &live_fp,
                    nonce,
                })
            }
            McpProposalDecision::ApproveAndCommit {
                approval_token,
                fallback_nonce,
            } => {
                let token = resolve_decision_token(DecisionTokenContext {
                    verifier: self.verifier.as_ref(),
                    supplied: approval_token.map(|t| *t),
                    fallback_nonce,
                    run,
                    proposal_id: meta.proposal_id,
                    action,
                    reviewer_actor: meta.reviewer_actor,
                    document_id: meta.document_id,
                    revision: live_rev,
                    live_fp: &live_fp,
                    now_epoch_secs: meta.now_epoch_secs,
                })?;
                self.verifier
                    .verify_and_consume(&VerifyApprovalTokenRequest {
                        token: &token,
                        expected_proposal_id: meta.proposal_id,
                        expected_action: action,
                        expected_actor: &token.actor,
                        expected_doc_id: meta.document_id,
                        expected_revision: live_rev,
                        expected_fingerprint: &live_fp,
                        now_epoch_secs: meta.now_epoch_secs,
                    })
                    .map_err(|err| ApplicationError::ApprovalRejected {
                        reason: err.message,
                    })?;
                let summary_text =
                    extract_patch_summary(&run.artifact, "Approved proposal from human reviewer");
                next_doc.meta.id = meta.document_id.to_string();
                next_doc.document_revision = if create_only {
                    0
                } else {
                    live_rev.saturating_add(1)
                };
                let next_doc = canonicalize_document(&next_doc);
                let new_fp = fingerprint_topology(&next_doc)?;
                let receipt = build_terminal_receipt(
                    run,
                    "committed",
                    Some(meta.reviewer_actor),
                    Some(meta.reviewer_actor),
                    summary_text.clone(),
                    serde_json::json!({
                        "document_id": next_doc.meta.id,
                        "document_revision": next_doc.document_revision,
                        "topology_fingerprint": new_fp,
                    }),
                    meta.now_epoch_secs,
                );
                let (summary, version) = lifecycle.commit_document_atomic_with_v6_run_cas(
                    AtomicCommitSpec {
                        expected_revision: expected_cas_rev,
                        document: &next_doc,
                        actor: meta.reviewer_actor,
                        summary: &summary_text,
                        parent_version_id: None,
                        audit_action: "commit_mcp_proposal",
                        audit_details: serde_json::json!({
                            "proposal_id": meta.proposal_id,
                            "document_revision": next_doc.document_revision,
                            "summary": summary_text
                        }),
                        run_cas: None,
                        now_epoch_secs: meta.now_epoch_secs,
                    },
                    RunCasSpec {
                        run_id: meta.proposal_id,
                        expected_status: &run.status,
                        expected_state_revision: run.state_revision,
                        new_status: "committed",
                        now_epoch_secs: meta.now_epoch_secs,
                        terminal_receipt: Some(&receipt),
                    },
                )?;
                Ok(McpProposalDecisionOutcome::Committed(Box::new(
                    McpProposalCommittedOutcome {
                        proposal_id: meta.proposal_id.to_string(),
                        document: next_doc,
                        summary,
                        version,
                        approval_token_id: token.token_id,
                    },
                )))
            }
            McpProposalDecision::Reject => Ok(McpProposalDecisionOutcome::Rejected {
                proposal_id: meta.proposal_id.to_string(),
            }),
        }
    }
}

pub(crate) fn is_create_only_proposal(run: &ProposalRecord) -> Result<bool, ApplicationError> {
    if run.is_pre_document_draft {
        return Ok(true);
    }
    if run.document_revision == 0
        && ProposalKindRegistry::default_registry()
            .get(&run.kind)
            .is_some_and(|h| h.supports_create_only_at_rev_zero())
    {
        return Ok(true);
    }
    Ok(false)
}

pub(crate) fn resolve_action_for_doc_candidate(
    run: &ProposalRecord,
    create_only: bool,
) -> ApprovalAction {
    if !create_only
        && run
            .artifact
            .get("target_action")
            .and_then(|v| v.as_str())
            .is_some_and(|a| a == "import_overwrite")
    {
        ApprovalAction::ImportOverwrite
    } else {
        ApprovalAction::CommitAiProposal
    }
}
