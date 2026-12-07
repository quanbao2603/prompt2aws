//! In-process MCP proposal inbox, visual preview, and approval decision IPC (`WLP-3`).

use p2a_application::{
    ApplicationError, DecideMcpProposalRequest, McpProposalDecision, McpProposalDecisionOutcome,
};
use p2a_ports::{ApprovalActor, ApprovalToken};
use serde_json::json;

use crate::{
    next_random_nonce, unix_now, DesktopIpcBridge, DesktopIpcResponse, API_CONTRACT_VERSION,
};

impl DesktopIpcBridge {
    pub fn p2a_list_mcp_proposals(&self, document_id: &str) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let proposals =
                self.services
                    .runtime_runs
                    .list_mcp_proposals_inbox(document_id, unix_now(), 50)?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "schema_version": 1,
                "proposals": proposals
            }))
        })())
    }

    pub fn p2a_preview_mcp_proposal(
        &self,
        document_id: &str,
        proposal_id: &str,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let bundle = self.services.runtime_runs.preview_mcp_proposal(
                document_id,
                proposal_id,
                unix_now(),
            )?;
            let mut val = serde_json::to_value(&bundle)
                .map_err(|e| DesktopIpcResponse::err("SERIALIZE_ERROR", e.to_string()))?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert("api_version".to_string(), json!(API_CONTRACT_VERSION));
                obj.insert("schema_version".to_string(), json!(1));
            }
            Ok(val)
        })())
    }

    pub fn p2a_decide_mcp_proposal(
        &self,
        document_id: &str,
        proposal_id: &str,
        decision: &str,
        expected_document_revision: Option<u64>,
        approval_token: Option<ApprovalToken>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let parsed = match decision.trim().to_ascii_lowercase().as_str() {
                "reject" => McpProposalDecision::Reject,
                "mark_approved" => McpProposalDecision::MarkApproved {
                    nonce: next_random_nonce()?,
                },
                "approve" => McpProposalDecision::ApproveAndCommit {
                    approval_token: approval_token.map(Box::new),
                    fallback_nonce: None,
                },
                _ => {
                    return Err(DesktopIpcResponse::err(
                        "INVALID_DECISION",
                        "decision must be 'approve', 'mark_approved', or 'reject'",
                    ));
                }
            };
            let outcome = self
                .services
                .runtime_runs
                .decide_mcp_proposal(DecideMcpProposalRequest {
                    document_id: document_id.to_string(),
                    proposal_id: proposal_id.to_string(),
                    decision: parsed,
                    reviewer_actor: ApprovalActor::WebUser,
                    expected_document_revision,
                    now_epoch_secs: unix_now(),
                })
                .map_err(|err| match &err {
                    ApplicationError::ApprovalRejected { reason }
                        if reason.contains("explicit approval token is required") =>
                    {
                        DesktopIpcResponse::err("APP_APPROVAL_REQUIRED", err.to_string())
                    }
                    _ => DesktopIpcResponse::from_app(err),
                })?;

            Ok(match outcome {
                McpProposalDecisionOutcome::Rejected { proposal_id } => json!({
                    "api_version": API_CONTRACT_VERSION,
                    "proposal_id": proposal_id,
                    "status": "rejected",
                    "committed": false
                }),
                McpProposalDecisionOutcome::MarkedApproved {
                    proposal_id,
                    approval_token_id,
                } => json!({
                    "api_version": API_CONTRACT_VERSION,
                    "proposal_id": proposal_id,
                    "status": "approved_by_human",
                    "committed": false,
                    "approval_token_id": approval_token_id
                }),
                McpProposalDecisionOutcome::Committed(committed) => json!({
                    "api_version": API_CONTRACT_VERSION,
                    "proposal_id": committed.proposal_id,
                    "status": "committed",
                    "committed": true,
                    "document": committed.document,
                    "summary": committed.summary,
                    "version": committed.version
                }),
            })
        })())
    }
}
