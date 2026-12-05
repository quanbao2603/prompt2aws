//! Human-in-the-loop MCP proposal listing and approval/rejection decision routes (`T3.2`, `P0-2`, `P0-3`).

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{DecideMcpProposalRequest, McpProposalDecision, McpProposalDecisionOutcome};
use p2a_ports::ApprovalActor;

use crate::dto::{ApiError, DecideMcpProposalRequestDto, API_CONTRACT_VERSION};
use crate::middleware::generate_random_nonce;
use crate::routes::{server_join_error, unix_now_secs};
use crate::state::ServerState;

/// `GET /api/v1/documents/{id}/mcp-proposals` — Lists pending proposals persisted by `prompt2aws-mcp` (`T3.2`).
pub async fn list_mcp_proposals_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let runs = tokio::task::spawn_blocking(move || {
        services
            .runtime_runs
            .list_pending_mcp_proposals(&id, now, 50)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let pending: Vec<serde_json::Value> = runs
        .into_iter()
        .map(|r| {
            serde_json::json!({
                "proposal_id": r.run_id,
                "document_id": r.document_id,
                "base_revision": r.document_revision,
                "fingerprint": r.fingerprint,
                "status": r.status,
                "created_at_epoch_secs": r.created_at_epoch_secs,
                "expires_at_epoch_secs": r.expires_at_epoch_secs,
                "diff": r.artifact.get("diff").cloned().unwrap_or(serde_json::Value::Null),
                "actor": r.artifact.get("approval_binding").and_then(|t| t.get("actor")).cloned().unwrap_or(serde_json::Value::Null)
            })
        })
        .collect();

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "proposals": pending
    })))
}

fn parse_mcp_decision(
    req: DecideMcpProposalRequestDto,
) -> Result<(String, McpProposalDecision, Option<u64>), ApiError> {
    let decision_str = req.decision.trim().to_ascii_lowercase();
    let decision = match decision_str.as_str() {
        "reject" => McpProposalDecision::Reject,
        "mark_approved" => {
            let nonce = generate_random_nonce().map_err(|err| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "SECURITY_RNG_ERROR",
                    err,
                    false,
                )
            })?;
            McpProposalDecision::MarkApproved { nonce }
        }
        "approve" => {
            let fallback_nonce = if req.approval_token.is_none() {
                Some(generate_random_nonce().map_err(|err| {
                    ApiError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "SECURITY_RNG_ERROR",
                        err,
                        false,
                    )
                })?)
            } else {
                None
            };
            McpProposalDecision::ApproveAndCommit {
                approval_token: req.approval_token.map(Box::new),
                fallback_nonce,
            }
        }
        _ => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_DECISION",
                "decision must be 'approve', 'mark_approved', or 'reject'",
                false,
            ));
        }
    };
    Ok((decision_str, decision, req.expected_document_revision))
}

fn format_mcp_decision_outcome(outcome: McpProposalDecisionOutcome) -> serde_json::Value {
    match outcome {
        McpProposalDecisionOutcome::Rejected { proposal_id } => serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "proposal_id": proposal_id,
            "status": "rejected",
            "committed": false
        }),
        McpProposalDecisionOutcome::MarkedApproved {
            proposal_id,
            approval_token_id,
        } => serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "proposal_id": proposal_id,
            "status": "approved_by_human",
            "committed": false,
            "approval_token_id": approval_token_id
        }),
        McpProposalDecisionOutcome::Committed(committed) => serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "proposal_id": committed.proposal_id,
            "status": "committed",
            "committed": true,
            "document": committed.document,
            "summary": committed.summary,
            "version": committed.version
        }),
    }
}

/// `POST /api/v1/documents/{id}/mcp-proposals/{pid}/decide` — Web Canvas approves, marks
/// human-approved (`approved_by_human`), or rejects an MCP proposal (`T3.2`, `P0-2`, `P0-3`).
pub async fn decide_mcp_proposal_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath((doc_id, proposal_id)): AxumPath<(String, String)>,
    Json(req): Json<DecideMcpProposalRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (decision_str, decision, expected_document_revision) = parse_mcp_decision(req)?;
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let doc_id_clone = doc_id.clone();
    let pid_clone = proposal_id.clone();

    let outcome = tokio::task::spawn_blocking(move || {
        services
            .runtime_runs
            .decide_mcp_proposal(DecideMcpProposalRequest {
                document_id: doc_id_clone,
                proposal_id: pid_clone,
                decision,
                reviewer_actor: ApprovalActor::WebUser,
                expected_document_revision,
                now_epoch_secs: now,
            })
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let body = format_mcp_decision_outcome(outcome);
    state.emit_event(
        "mcp_proposal_decided",
        serde_json::json!({
            "document_id": doc_id,
            "proposal_id": proposal_id,
            "decision": decision_str
        }),
    );
    Ok(Json(body))
}
