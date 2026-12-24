//! Human-in-the-loop MCP proposal listing, 5-kind discriminated preview, and CAS decision
//! routes (`/documents/{id}/mcp-proposals*` and `/mcp-proposals*`, `T3.2`, `ADR-013`).

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{
    AppServices, DecideProposalCasRequest, McpProposalDecision, McpProposalDecisionOutcome,
    ALL_PROPOSAL_KINDS,
};
use p2a_ports::{ApprovalActor, ProposalQueryFilter};

use crate::dto::{
    ApiError, DecideMcpProposalRequestDto, WorkspaceProposalsQuery, API_CONTRACT_VERSION,
};
use crate::runtime_support::{server_join_error, unix_now_secs};
use crate::state::{AppFacadeState, SseEventHub};

/// `GET /api/v1/documents/{id}/mcp-proposals` — Lists inbox proposals across all 5 kinds.
pub async fn list_mcp_proposals_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    list_proposals_inner(app, Some(id), false, None, 50).await
}

/// `GET /api/v1/mcp-proposals` — Workspace-wide inbox across all 5 kinds (incl. pre-doc drafts).
pub async fn list_workspace_mcp_proposals_handler(
    State(app): State<AppFacadeState>,
    Query(q): Query<WorkspaceProposalsQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let doc_id = q
        .document_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let include_decided = q.include_decided.unwrap_or(false);
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    list_proposals_inner(app, doc_id, include_decided, q.cursor, limit).await
}

async fn list_proposals_inner(
    app: AppFacadeState,
    doc_id: Option<String>,
    include_decided: bool,
    cursor: Option<String>,
    limit: usize,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let now = unix_now_secs();
    let payload = tokio::task::spawn_blocking(move || {
        if include_decided || cursor.is_some() {
            let (proposals, next_cursor) = services.proposal_workflow().list_proposals_paged(
                &ProposalQueryFilter {
                    document_id: doc_id,
                    kinds: Some(
                        ALL_PROPOSAL_KINDS
                            .iter()
                            .map(|s| (*s).to_string())
                            .collect(),
                    ),
                    statuses: None,
                    include_terminal: include_decided,
                    include_receipts: include_decided,
                    cursor,
                    limit,
                },
                now,
            )?;
            Ok::<_, p2a_application::ApplicationError>(serde_json::json!({
                "api_version": API_CONTRACT_VERSION,
                "schema_version": 2,
                "proposals": proposals,
                "next_cursor": next_cursor
            }))
        } else {
            let proposals = services.proposal_workflow().list_mcp_proposals_workspace(
                doc_id.as_deref(),
                now,
                limit,
            )?;
            Ok(serde_json::json!({
                "api_version": API_CONTRACT_VERSION,
                "schema_version": 1,
                "proposals": proposals
            }))
        }
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    Ok(Json(payload))
}

/// `GET /api/v1/documents/{id}/mcp-proposals/{pid}/preview`
pub async fn preview_mcp_proposal_handler(
    State(app): State<AppFacadeState>,
    AxumPath((doc_id, proposal_id)): AxumPath<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    preview_proposal_inner(app, Some(doc_id), proposal_id).await
}

/// `GET /api/v1/mcp-proposals/{pid}/preview` — Workspace-scoped preview across all 5 kinds.
pub async fn preview_workspace_mcp_proposal_handler(
    State(app): State<AppFacadeState>,
    AxumPath(proposal_id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    preview_proposal_inner(app, None, proposal_id).await
}

async fn preview_proposal_inner(
    app: AppFacadeState,
    doc_id: Option<String>,
    proposal_id: String,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let now = unix_now_secs();
    let bundle = tokio::task::spawn_blocking(move || {
        services.proposal_workflow().preview_mcp_proposal_workspace(
            doc_id.as_deref(),
            &proposal_id,
            now,
        )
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
    services: &AppServices,
    req: DecideMcpProposalRequestDto,
) -> Result<(String, McpProposalDecision, Option<u64>, Option<u64>), ApiError> {
    let decision_str = req.decision.trim().to_ascii_lowercase();
    let decision = match decision_str.as_str() {
        "reject" => McpProposalDecision::Reject,
        "mark_approved" => {
            let nonce = services
                .auth_model()
                .random_nonce_hex()
                .map_err(ApiError::from_app)?;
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
    Ok((
        decision_str,
        decision,
        req.expected_document_revision,
        req.expected_state_revision,
    ))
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
        McpProposalDecisionOutcome::Applied(applied) => serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "proposal_id": applied.proposal_id,
            "kind": applied.kind,
            "status": applied.status,
            "committed": true,
            "deleted": applied.status == "deleted",
            "document_id": applied.document_id,
            "document_revision": applied.document_revision,
            "written_rel_paths": applied.written_rel_paths,
            "summary_redacted": applied.summary
        }),
    }
}

/// `POST /api/v1/documents/{id}/mcp-proposals/{pid}/decide`
pub async fn decide_mcp_proposal_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath((doc_id, proposal_id)): AxumPath<(String, String)>,
    Json(req): Json<DecideMcpProposalRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    decide_proposal_inner(app, sse_hub, Some(doc_id), proposal_id, req).await
}

/// `POST /api/v1/mcp-proposals/{pid}/decide` — Workspace-scoped decision across all 5 kinds.
pub async fn decide_workspace_mcp_proposal_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(proposal_id): AxumPath<String>,
    Json(req): Json<DecideMcpProposalRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    decide_proposal_inner(app, sse_hub, None, proposal_id, req).await
}

async fn decide_proposal_inner(
    app: AppFacadeState,
    sse_hub: SseEventHub,
    doc_id: Option<String>,
    proposal_id: String,
    req: DecideMcpProposalRequestDto,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (decision_str, decision, expected_document_revision, expected_state_revision) =
        parse_mcp_decision(app.services(), req)?;
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let now = unix_now_secs();
    let doc_id_clone = doc_id.clone();
    let pid_clone = proposal_id.clone();

    let (outcome, resolved_doc_id, deleted_doc_id) = tokio::task::spawn_blocking(move || {
        let outcome =
            services
                .proposal_workflow()
                .decide_proposal_cas(DecideProposalCasRequest {
                    proposal_id: pid_clone,
                    document_id: doc_id_clone.clone(),
                    decision,
                    reviewer_actor: ApprovalActor::WebUser,
                    expected_document_revision,
                    expected_state_revision,
                    now_epoch_secs: now,
                })?;
        let mut resolved_doc = doc_id_clone.unwrap_or_default();
        let mut deleted_doc = None;
        match &outcome {
            McpProposalDecisionOutcome::Committed(committed) => {
                resolved_doc = committed.document.meta.id.clone();
                sse_blocking.record_internal_doc_revision(
                    &committed.document.meta.id,
                    committed.document.document_revision,
                );
            }
            McpProposalDecisionOutcome::Applied(applied) => {
                resolved_doc = applied.document_id.clone();
                if applied.status == "deleted" {
                    deleted_doc = Some(applied.document_id.clone());
                } else {
                    sse_blocking.record_internal_doc_revision(
                        &applied.document_id,
                        applied.document_revision,
                    );
                }
            }
            _ => {}
        }
        Ok::<_, p2a_application::ApplicationError>((outcome, resolved_doc, deleted_doc))
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let body = format_mcp_decision_outcome(outcome);
    if let Some(del_id) = deleted_doc_id {
        sse_hub.emit_event(
            "document_deleted",
            serde_json::json!({ "schema_version": 1, "document_id": del_id }),
        );
    }
    sse_hub.emit_event(
        "mcp_proposal_decided",
        serde_json::json!({
            "document_id": resolved_doc_id,
            "proposal_id": proposal_id,
            "decision": decision_str
        }),
    );
    Ok(Json(body))
}
