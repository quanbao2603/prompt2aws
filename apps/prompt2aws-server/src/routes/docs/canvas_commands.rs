//! Thin atomic canvas command routes (`add-element`, `auto-layout`) (`P0-8`).
//!
//! Every handler delegates 100% of validation, layout, and single-revision atomic persistence
//! to `Arc<AppServices>` (`p2a-application`) inside `tokio::task::spawn_blocking`.

use axum::extract::{Path as AxumPath, State};
use axum::Json;
use p2a_application::{
    AddElementRequest, AutoLayoutRequest, DuplicateElementsRequest, MoveNodeParentRequest,
};
use p2a_ports::ApprovalActor;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::runtime_support::{server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::{AppFacadeState, SseEventHub};

/// `POST /api/v1/documents/{id}/commands/add-element` — Atomically adds a service/resource node
/// (with optional quick-connect edge) OR an AWS container (validated by `p2a-validator`), pins
/// ONLY the added element if `pin_position` is provided, and commits in 1 revision/version.
pub async fn add_element_command_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<AddElementRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let now = unix_now_secs();

    let res = tokio::task::spawn_blocking(move || {
        let res = services.document_commands().add_element_atomic(
            &id,
            &req,
            &ApprovalActor::CanvasUser,
            now,
            cancel.as_ref(),
        )?;
        sse_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        Ok::<_, p2a_application::ApplicationError>(res)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    sse_hub.emit_event(
        "topology_updated",
        serde_json::json!({
            "document_id": res.summary.id,
            "revision": res.summary.document_revision,
            "topology_fingerprint": res.topology_fingerprint
        }),
    );

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": res.document,
        "summary": res.summary,
        "version": res.version,
        "validation": res.validation,
        "topology_fingerprint": res.topology_fingerprint,
        "full_fingerprint": res.full_fingerprint,
        "layouts": res.layouts,
        "added_id": res.added_id,
        "added_type": res.added_type,
        "added_edge_id": res.added_edge_id
    })))
}

/// `POST /api/v1/documents/{id}/commands/auto-layout` — Atomically adopts visually contained
/// elements into their innermost AWS-scope-valid enclosing container, clears `layout_overrides`,
/// recomputes clean Rust layout, and commits in 1 revision/version.
pub async fn auto_layout_command_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<AutoLayoutRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let now = unix_now_secs();

    let res = tokio::task::spawn_blocking(move || {
        let res = services.document_commands().auto_layout_atomic(
            &id,
            &req,
            &ApprovalActor::CanvasUser,
            now,
            cancel.as_ref(),
        )?;
        sse_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        Ok::<_, p2a_application::ApplicationError>(res)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    sse_hub.emit_event(
        "layout_updated",
        serde_json::json!({
            "document_id": res.summary.id,
            "revision": res.summary.document_revision
        }),
    );

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": res.document,
        "summary": res.summary,
        "version": res.version,
        "validation": res.validation,
        "topology_fingerprint": res.topology_fingerprint,
        "full_fingerprint": res.full_fingerprint,
        "layouts": res.layouts,
        "adopted_count": res.adopted_count
    })))
}

/// `POST /api/v1/documents/{id}/commands/move-node-parent` — Atomically reparents a node
/// into a container (or page root), optionally pins ONLY that node, validates AWS scope,
/// recomputes Rust layout, and commits in 1 revision/version.
pub async fn move_node_parent_command_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<MoveNodeParentRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let now = unix_now_secs();

    let res = tokio::task::spawn_blocking(move || {
        let res = services.document_commands().move_node_parent_atomic(
            &id,
            &req,
            &ApprovalActor::CanvasUser,
            now,
            cancel.as_ref(),
        )?;
        sse_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        Ok::<_, p2a_application::ApplicationError>(res)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    sse_hub.emit_event(
        "topology_updated",
        serde_json::json!({
            "document_id": res.summary.id,
            "revision": res.summary.document_revision,
            "topology_fingerprint": res.topology_fingerprint
        }),
    );

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": res.document,
        "summary": res.summary,
        "version": res.version,
        "validation": res.validation,
        "topology_fingerprint": res.topology_fingerprint,
        "full_fingerprint": res.full_fingerprint,
        "layouts": res.layouts,
        "node_id": res.node_id,
        "new_parent_id": res.new_parent_id
    })))
}

/// `POST /api/v1/documents/{id}/commands/duplicate` — Atomically duplicates selected elements
/// or pastes a canonical snapshot preserving 100% of semantic fields and pinned positions in
/// ONE single revision/version/audit record (`F-R17-05`).
pub async fn duplicate_elements_command_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<DuplicateElementsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let now = unix_now_secs();

    let res = tokio::task::spawn_blocking(move || {
        let res = services.document_commands().duplicate_elements_atomic(
            &id,
            &req,
            &ApprovalActor::CanvasUser,
            now,
            cancel.as_ref(),
        )?;
        sse_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        Ok::<_, p2a_application::ApplicationError>(res)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    sse_hub.emit_event(
        "topology_updated",
        serde_json::json!({
            "document_id": res.summary.id,
            "revision": res.summary.document_revision,
            "topology_fingerprint": res.topology_fingerprint
        }),
    );

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": res.document,
        "summary": res.summary,
        "version": res.version,
        "validation": res.validation,
        "topology_fingerprint": res.topology_fingerprint,
        "full_fingerprint": res.full_fingerprint,
        "layouts": res.layouts,
        "duplicated_ids": res.duplicated_ids,
        "duplicated_edge_ids": res.duplicated_edge_ids,
        "id_map": res.id_map,
        "fidelity_warnings": res.fidelity_warnings
    })))
}
