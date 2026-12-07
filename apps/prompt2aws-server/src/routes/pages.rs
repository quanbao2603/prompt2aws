//! Multi-page CRUD routes (`POST /pages`, `PATCH /pages/{page_id}`, `DELETE /pages/{page_id}`).

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::workspace_service::{delete_page_proposal_id, PageMutationResult};
use p2a_application::{AppServices, RenderArchitectureRequest, WorkspaceDocumentService};
use p2a_ports::{ApprovalAction, ApprovalActor, ApprovalToken, NeverCancelled};
use p2a_schema::{fingerprint_full, fingerprint_topology, FlowDirection};
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::middleware::generate_random_nonce;
use crate::routes::{server_join_error, unix_now_secs};
use crate::state::ServerState;

#[derive(Debug, Deserialize)]
pub struct AddPageRequestDto {
    pub expected_document_revision: u64,
    pub name: String,
    #[serde(default)]
    pub direction: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RenamePageRequestDto {
    pub expected_document_revision: u64,
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct DeletePageRequestDto {
    pub expected_document_revision: u64,
    #[serde(default)]
    pub approved: bool,
    #[serde(default)]
    pub approval_token: Option<ApprovalToken>,
}

fn parse_flow_direction(raw: Option<&str>) -> Result<Option<FlowDirection>, ApiError> {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    match val.to_ascii_uppercase().as_str() {
        "LR" => Ok(Some(FlowDirection::Lr)),
        "TB" => Ok(Some(FlowDirection::Tb)),
        "RL" => Ok(Some(FlowDirection::Rl)),
        "BT" => Ok(Some(FlowDirection::Bt)),
        _ => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_FLOW_DIRECTION",
            format!("unsupported page direction '{val}' (expected LR|TB|RL|BT)"),
            false,
        )),
    }
}

fn resolve_delete_page_approval_token(
    services: &AppServices,
    ws: &WorkspaceDocumentService<'_>,
    doc_id: &str,
    page_id: &str,
    req: &DeletePageRequestDto,
    now: u64,
) -> Result<Option<ApprovalToken>, ApiError> {
    if let Some(supplied) = &req.approval_token {
        return Ok(Some(supplied.clone()));
    }
    if !req.approved {
        return Ok(None);
    }
    let Some(live_doc) = ws.open_document(doc_id).map_err(ApiError::from_app)? else {
        return Ok(None);
    };
    if live_doc.document_revision != req.expected_document_revision || live_doc.pages.len() <= 1 {
        return Ok(None);
    }
    let Some(target_page) = live_doc.pages.iter().find(|p| p.id == page_id) else {
        return Ok(None);
    };
    let is_non_empty = !target_page.topology.containers.is_empty()
        || !target_page.topology.nodes.is_empty()
        || !target_page.topology.edges.is_empty();
    if !is_non_empty {
        return Ok(None);
    }
    let live_fp = fingerprint_topology(&live_doc).map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "FINGERPRINT_ERROR",
            err.to_string(),
            false,
        )
    })?;
    let nonce = generate_random_nonce().map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SECURITY_RNG_ERROR",
            err,
            false,
        )
    })?;
    let signed = WorkspaceDocumentService::issue_signed_action_token(
        &delete_page_proposal_id(page_id),
        ApprovalAction::DeleteContainerWithChildren,
        ApprovalActor::WebUser,
        doc_id,
        req.expected_document_revision,
        &live_fp,
        now,
        300,
        nonce,
        services.approval_verifier.as_ref(),
    )
    .map_err(ApiError::from_app)?;
    Ok(Some(signed))
}

fn page_mutation_response(
    state: &ServerState,
    res: PageMutationResult,
    layouts: Option<serde_json::Value>,
) -> Json<serde_json::Value> {
    let topo_fp = fingerprint_topology(&res.document).unwrap_or_default();
    let full_fp = fingerprint_full(&res.document).unwrap_or_default();
    state.emit_event(
        "topology_updated",
        serde_json::json!({
            "document_id": res.summary.id,
            "revision": res.summary.document_revision,
            "topology_fingerprint": res.summary.topology_fingerprint,
            "page_id": res.page_id
        }),
    );
    Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "page_id": res.page_id,
        "document": res.document,
        "document_revision": res.document.document_revision,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": res.summary,
        "version": res.version,
        "layouts": layouts.unwrap_or_else(|| serde_json::json!([]))
    }))
}

/// `POST /api/v1/documents/{id}/pages` — Appends a new empty page atomically via CAS.
pub async fn add_page_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<AddPageRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let direction = parse_flow_direction(req.direction.as_deref())?;
    let services = Arc::clone(&state.services);
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let (res, layouts) = tokio::task::spawn_blocking(move || {
        let res = services
            .workspace()
            .add_page(
                &id,
                req.expected_document_revision,
                &req.name,
                direction,
                &ApprovalActor::WebUser,
                now,
            )
            .map_err(ApiError::from_app)?;
        state_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        let layouts = services
            .render_architecture(
                &res.document,
                &RenderArchitectureRequest::default(),
                &NeverCancelled,
            )
            .ok()
            .and_then(|r| serde_json::to_value(r.layouts).ok());
        Ok::<_, ApiError>((res, layouts))
    })
    .await
    .map_err(server_join_error)??;

    Ok(page_mutation_response(&state, res, layouts))
}

/// `PATCH /api/v1/documents/{id}/pages/{page_id}` — Renames an existing page atomically via CAS.
pub async fn rename_page_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath((id, page_id)): AxumPath<(String, String)>,
    Json(req): Json<RenamePageRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let (res, layouts) = tokio::task::spawn_blocking(move || {
        let res = services
            .workspace()
            .rename_page(
                &id,
                req.expected_document_revision,
                &page_id,
                &req.name,
                &ApprovalActor::WebUser,
                now,
            )
            .map_err(ApiError::from_app)?;
        state_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        let layouts = services
            .render_architecture(
                &res.document,
                &RenderArchitectureRequest::default(),
                &NeverCancelled,
            )
            .ok()
            .and_then(|r| serde_json::to_value(r.layouts).ok());
        Ok::<_, ApiError>((res, layouts))
    })
    .await
    .map_err(server_join_error)??;

    Ok(page_mutation_response(&state, res, layouts))
}

/// `DELETE /api/v1/documents/{id}/pages/{page_id}` — Deletes a page atomically via CAS + approval gate.
pub async fn delete_page_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath((id, page_id)): AxumPath<(String, String)>,
    Json(req): Json<DeletePageRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let (res, layouts) = tokio::task::spawn_blocking(move || {
        let ws = services.workspace();
        let approval_token =
            resolve_delete_page_approval_token(&services, &ws, &id, &page_id, &req, now)?;
        let res = ws
            .delete_page(
                &id,
                req.expected_document_revision,
                &page_id,
                &ApprovalActor::WebUser,
                approval_token.as_ref(),
                services.approval_verifier.as_ref(),
                now,
            )
            .map_err(ApiError::from_app)?;
        state_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        let layouts = services
            .render_architecture(
                &res.document,
                &RenderArchitectureRequest::default(),
                &NeverCancelled,
            )
            .ok()
            .and_then(|r| serde_json::to_value(r.layouts).ok());
        Ok::<_, ApiError>((res, layouts))
    })
    .await
    .map_err(server_join_error)??;

    Ok(page_mutation_response(&state, res, layouts))
}
