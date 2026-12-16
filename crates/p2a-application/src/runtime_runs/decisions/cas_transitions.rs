//! Atomic `state_revision` CAS transitions for proposal rejection and human pre-approval.

use p2a_ports::{
    ApprovalAction, ApprovalActor, AuditEventRecord, ProposalRecord, RunStateCasUpdate,
};

use super::decision_service::ProposalDecisionService;
use super::handoff_helpers::extract_patch_summary;
use super::token_helpers::{build_terminal_receipt, DecisionMeta};
use crate::approval_tokens::{ApprovalTokenService, IssueActionTokenRequest};
use crate::runtime_runs::proposal_dtos::McpProposalDecisionOutcome;
use crate::ApplicationError;

pub(crate) struct MarkApprovedCasRequest<'a> {
    pub run: &'a ProposalRecord,
    pub meta: &'a DecisionMeta<'a>,
    pub action: ApprovalAction,
    pub binding_proposal_id: &'a str,
    pub live_revision: u64,
    pub live_fp: &'a str,
    pub nonce: String,
}

impl ProposalDecisionService {
    pub(super) fn reject_proposal_cas(
        &self,
        run: &ProposalRecord,
        reviewer: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let reviewer_label = reviewer.audit_label();
        let mut updated_artifact = run.artifact.clone();
        if let Some(obj) = updated_artifact.as_object_mut() {
            obj.insert(
                "rejected_by".to_string(),
                serde_json::Value::String(reviewer_label.clone()),
            );
            obj.insert(
                "rejected_at_epoch_secs".to_string(),
                serde_json::Value::Number(now_epoch_secs.into()),
            );
        }
        let audit_event = AuditEventRecord {
            event_id: self
                .audit_seq
                .next_event_id("reject_proposal", self.entropy.as_ref())?,
            document_id: Some(run.target_document_id.clone()),
            actor: reviewer_label,
            action: "reject_proposal".to_string(),
            status: "succeeded".to_string(),
            details_redacted: serde_json::json!({
                "proposal_id": run.run_id,
                "kind": run.kind,
                "state_revision": run.state_revision.saturating_add(1),
            }),
            created_at_epoch_secs: now_epoch_secs,
        };
        let summary_text = extract_patch_summary(&run.artifact, &format!("Rejected {}", run.kind));
        let receipt = build_terminal_receipt(
            run,
            "rejected",
            Some(reviewer),
            None,
            summary_text,
            serde_json::json!({ "document_id": run.target_document_id }),
            now_epoch_secs,
        );
        self.proposal_lifecycle
            .transition_run_cas(RunStateCasUpdate {
                run_id: &run.run_id,
                expected_status: &run.status,
                expected_state_revision: run.state_revision,
                new_status: "rejected",
                updated_artifact: Some(&updated_artifact),
                now_epoch_secs,
                audit_event: Some(&audit_event),
                terminal_receipt: Some(&receipt),
            })?;
        Ok(McpProposalDecisionOutcome::Rejected {
            proposal_id: run.run_id.clone(),
        })
    }

    pub(crate) fn mark_proposal_approved_cas(
        &self,
        req: MarkApprovedCasRequest<'_>,
    ) -> Result<McpProposalDecisionOutcome, ApplicationError> {
        let bound_actor = resolve_mark_approved_actor(&req.run.artifact, req.meta.reviewer_actor);
        let ttl = req
            .run
            .expires_at_epoch_secs
            .map(|exp| {
                exp.saturating_sub(req.meta.now_epoch_secs)
                    .clamp(60, 86_400)
            })
            .unwrap_or(900);
        let signed_token = ApprovalTokenService::issue_signed_action_token_req(
            IssueActionTokenRequest {
                proposal_id: req.binding_proposal_id,
                action: req.action,
                actor: bound_actor,
                document_id: req.meta.document_id,
                expected_revision: req.live_revision,
                topology_fingerprint: req.live_fp,
                now_epoch_secs: req.meta.now_epoch_secs,
                ttl_secs: ttl,
                nonce: req.nonce,
            },
            self.verifier.as_ref(),
        )?;
        let mut updated_artifact = req.run.artifact.clone();
        if let Some(obj) = updated_artifact.as_object_mut() {
            let tok_val = serde_json::to_value(&signed_token).map_err(|e| {
                ApplicationError::InvalidInput {
                    code: "SERIALIZE_ERROR",
                    message: e.to_string(),
                }
            })?;
            obj.insert("approval_binding".to_string(), tok_val);
            obj.insert(
                "approved_by".to_string(),
                serde_json::Value::String(req.meta.reviewer_actor.audit_label()),
            );
            obj.insert(
                "approved_at_epoch_secs".to_string(),
                serde_json::Value::Number(req.meta.now_epoch_secs.into()),
            );
        }
        let reviewer_label = req.meta.reviewer_actor.audit_label();
        let audit_event = AuditEventRecord {
            event_id: self
                .audit_seq
                .next_event_id("mark_proposal_approved", self.entropy.as_ref())?,
            document_id: Some(req.meta.document_id.to_string()),
            actor: reviewer_label,
            action: "mark_proposal_approved".to_string(),
            status: "succeeded".to_string(),
            details_redacted: serde_json::json!({
                "proposal_id": req.meta.proposal_id,
                "kind": req.run.kind,
                "state_revision": req.run.state_revision.saturating_add(1),
            }),
            created_at_epoch_secs: req.meta.now_epoch_secs,
        };
        self.proposal_lifecycle
            .transition_run_cas(RunStateCasUpdate {
                run_id: req.meta.proposal_id,
                expected_status: &req.run.status,
                expected_state_revision: req.run.state_revision,
                new_status: "approved_by_human",
                updated_artifact: Some(&updated_artifact),
                now_epoch_secs: req.meta.now_epoch_secs,
                audit_event: Some(&audit_event),
                terminal_receipt: None,
            })?;
        Ok(McpProposalDecisionOutcome::MarkedApproved {
            proposal_id: req.meta.proposal_id.to_string(),
            approval_token_id: signed_token.token_id,
        })
    }
}

fn resolve_mark_approved_actor(
    artifact: &serde_json::Value,
    reviewer_actor: &ApprovalActor,
) -> ApprovalActor {
    artifact
        .get("approval_binding")
        .and_then(|v| v.get("actor"))
        .and_then(parse_approval_actor_value)
        .or_else(|| {
            artifact
                .get("proposer_actor")
                .and_then(parse_approval_actor_value)
        })
        .unwrap_or_else(|| reviewer_actor.clone())
}

fn parse_approval_actor_value(value: &serde_json::Value) -> Option<ApprovalActor> {
    if let Ok(actor) = serde_json::from_value::<ApprovalActor>(value.clone()) {
        return Some(actor);
    }
    let raw = value.as_str()?.trim();
    if let Some(client) = raw
        .strip_prefix("mcp-agent:")
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        return Some(ApprovalActor::McpAgent {
            client: client.to_string(),
        });
    }
    match raw {
        "cli-user" => Some(ApprovalActor::CliUser),
        "web-user" => Some(ApprovalActor::WebUser),
        "canvas-user" => Some(ApprovalActor::CanvasUser),
        "ai-assistant" => Some(ApprovalActor::AiAssistant),
        "system" => Some(ApprovalActor::System),
        _ => None,
    }
}
