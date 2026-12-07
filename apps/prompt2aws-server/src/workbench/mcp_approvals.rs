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

/// `GET /api/v1/documents/{id}/mcp-proposals` — Lists inbox proposals (`pending_approval`,
/// `approved_by_human`, and unpurged `expired`) persisted by `prompt2aws-mcp` (`T3.2`, `WLP-3`).
pub async fn list_mcp_proposals_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let proposals = tokio::task::spawn_blocking(move || {
        services.runtime_runs.list_mcp_proposals_inbox(&id, now, 50)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "schema_version": 1,
        "proposals": proposals
    })))
}

/// `GET /api/v1/documents/{id}/mcp-proposals/{pid}/preview` — Validates and lays out a
/// persisted MCP proposal across all pages for human visual inspection (`WLP-3`).
pub async fn preview_mcp_proposal_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath((doc_id, proposal_id)): AxumPath<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let bundle = tokio::task::spawn_blocking(move || {
        services
            .runtime_runs
            .preview_mcp_proposal(&doc_id, &proposal_id, now)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let mut body = serde_json::to_value(&bundle).map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SERIALIZE_ERROR",
            err.to_string(),
            false,
        )
    })?;
    if let Some(obj) = body.as_object_mut() {
        obj.insert(
            "api_version".to_string(),
            serde_json::json!(API_CONTRACT_VERSION),
        );
        obj.insert("schema_version".to_string(), serde_json::json!(1));
    }
    Ok(Json(body))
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
        "approve" => McpProposalDecision::ApproveAndCommit {
            approval_token: req.approval_token.map(Box::new),
            fallback_nonce: None,
        },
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
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let doc_id_clone = doc_id.clone();
    let pid_clone = proposal_id.clone();

    let outcome = tokio::task::spawn_blocking(move || {
        let outcome = services
            .runtime_runs
            .decide_mcp_proposal(DecideMcpProposalRequest {
                document_id: doc_id_clone,
                proposal_id: pid_clone,
                decision,
                reviewer_actor: ApprovalActor::WebUser,
                expected_document_revision,
                now_epoch_secs: now,
            })?;
        if let McpProposalDecisionOutcome::Committed(ref committed) = outcome {
            state_blocking.record_internal_doc_revision(
                &committed.document.meta.id,
                committed.document.document_revision,
            );
        }
        Ok::<_, p2a_application::ApplicationError>(outcome)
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
