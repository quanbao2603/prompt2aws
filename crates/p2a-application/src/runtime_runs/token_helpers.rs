//! Approval token resolution and terminal receipt construction helpers for proposal decisions.

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, ProposalRecord,
    ProposalTerminalReceipt,
};
use serde_json::Value;

use super::handoff_helpers::extract_actor_label_from_artifact;
use crate::ai_service::approval_tokens::{ApprovalTokenService, IssueActionTokenRequest};
use crate::ApplicationError;

pub(crate) struct DecisionMeta<'a> {
    pub document_id: &'a str,
    pub proposal_id: &'a str,
    pub reviewer_actor: &'a ApprovalActor,
    pub now_epoch_secs: u64,
}

pub(crate) struct DecisionTokenContext<'a> {
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub supplied: Option<ApprovalToken>,
    pub fallback_nonce: Option<String>,
    pub run: &'a ProposalRecord,
    pub proposal_id: &'a str,
    pub action: ApprovalAction,
    pub reviewer_actor: &'a ApprovalActor,
    pub document_id: &'a str,
    pub revision: u64,
    pub live_fp: &'a str,
    pub now_epoch_secs: u64,
}

pub(crate) fn resolve_decision_token(
    ctx: DecisionTokenContext<'_>,
) -> Result<ApprovalToken, ApplicationError> {
    if let Some(tok) = ctx.supplied {
        return Ok(tok);
    }
    if let Some(raw_tok) = ctx.run.artifact.get("approval_binding").cloned() {
        return serde_json::from_value::<ApprovalToken>(raw_tok).map_err(|e| {
            ApplicationError::ApprovalRejected {
                reason: format!("invalid approval token in persisted proposal: {e}"),
            }
        });
    }
    let nonce = ctx
        .fallback_nonce
        .ok_or_else(|| ApplicationError::ApprovalRejected {
            reason: "explicit approval token is required before committing MCP proposal"
                .to_string(),
        })?;
    let ttl = ctx
        .run
        .expires_at_epoch_secs
        .map(|exp| exp.saturating_sub(ctx.now_epoch_secs).clamp(60, 86_400))
        .unwrap_or(300);
    ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: ctx.proposal_id,
            action: ctx.action,
            actor: ctx.reviewer_actor.clone(),
            document_id: ctx.document_id,
            expected_revision: ctx.revision,
            topology_fingerprint: ctx.live_fp,
            now_epoch_secs: ctx.now_epoch_secs,
            ttl_secs: ttl,
            nonce,
        },
        ctx.verifier,
    )
}

pub(crate) fn build_terminal_receipt(
    run: &ProposalRecord,
    terminal_status: &str,
    reviewer: Option<&ApprovalActor>,
    executor: Option<&ApprovalActor>,
    summary_redacted: String,
    result_metadata_json: Value,
    decided_at_epoch_secs: u64,
) -> ProposalTerminalReceipt {
    ProposalTerminalReceipt {
        run_id: run.run_id.clone(),
        target_document_id: run.target_document_id.clone(),
        kind: run.kind.clone(),
        terminal_status: terminal_status.to_string(),
        state_revision: run.state_revision.saturating_add(1),
        proposer_actor: extract_actor_label_from_artifact(&run.artifact)
            .unwrap_or_else(|| "unknown".to_string()),
        reviewer_actor: reviewer.map(ApprovalActor::audit_label),
        executor_actor: executor.map(ApprovalActor::audit_label),
        summary_redacted,
        result_metadata_json,
        created_at_epoch_secs: run.created_at_epoch_secs,
        decided_at_epoch_secs,
        retain_until_epoch_secs: decided_at_epoch_secs.saturating_add(7 * 86_400),
    }
}
