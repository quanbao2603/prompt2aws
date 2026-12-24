//! Multi-page CRUD routes (`POST /pages`, `PATCH /pages/{page_id}`, `DELETE /pages/{page_id}`).

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::workspace_service::PageMutationResult;
use p2a_application::{DeletePageWithApprovalRequest, RenderArchitectureRequest};
use p2a_ports::{ApprovalActor, ApprovalToken, NeverCancelled};
use p2a_schema::{fingerprint_full, fingerprint_topology, FlowDirection};
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::runtime_support::{server_join_error, unix_now_secs};
use crate::state::{AppFacadeState, SseEventHub};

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

fn page_mutation_response(
    sse_hub: &SseEventHub,
    res: PageMutationResult,
    layouts: Option<serde_json::Value>,
) -> Json<serde_json::Value> {
    let topo_fp = fingerprint_topology(&res.document).unwrap_or_default();
    let full_fp = fingerprint_full(&res.document).unwrap_or_default();
    sse_hub.emit_event(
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
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<AddPageRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let direction = parse_flow_direction(req.direction.as_deref())?;
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let now = unix_now_secs();
    let (res, layouts) = tokio::task::spawn_blocking(move || {
        let res = services
            .page_commands()
            .add_page(
                &id,
                req.expected_document_revision,
                &req.name,
                direction,
                &ApprovalActor::WebUser,
                now,
            )
            .map_err(ApiError::from_app)?;
        sse_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        let layouts = services
            .render_export()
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

    Ok(page_mutation_response(&sse_hub, res, layouts))
}

/// `PATCH /api/v1/documents/{id}/pages/{page_id}` — Renames an existing page atomically via CAS.
pub async fn rename_page_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath((id, page_id)): AxumPath<(String, String)>,
    Json(req): Json<RenamePageRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let now = unix_now_secs();
    let (res, layouts) = tokio::task::spawn_blocking(move || {
        let res = services
            .page_commands()
            .rename_page(
                &id,
                req.expected_document_revision,
                &page_id,
                &req.name,
                &ApprovalActor::WebUser,
                now,
            )
            .map_err(ApiError::from_app)?;
        sse_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        let layouts = services
            .render_export()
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

    Ok(page_mutation_response(&sse_hub, res, layouts))
}

/// `DELETE /api/v1/documents/{id}/pages/{page_id}` — Deletes a page atomically via CAS + approval gate.
pub async fn delete_page_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath((id, page_id)): AxumPath<(String, String)>,
    Json(req): Json<DeletePageRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let now = unix_now_secs();
    let (res, layouts) = tokio::task::spawn_blocking(move || {
        let res = services
            .page_commands()
            .delete_page_with_approval(DeletePageWithApprovalRequest {
                document_id: &id,
                expected_revision: req.expected_document_revision,
                page_id: &page_id,
                actor: &ApprovalActor::WebUser,
                approve_non_empty: req.approved,
                approval_token: req.approval_token.as_ref(),
                now_epoch_secs: now,
            })
            .map_err(ApiError::from_app)?;
        sse_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        let layouts = services
            .render_export()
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

    Ok(page_mutation_response(&sse_hub, res, layouts))
}
