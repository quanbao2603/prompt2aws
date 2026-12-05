//! Built-in AWS sample creation, example reset, and copy-to-project routes.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::Json;
use p2a_application::CreateFromSampleRequest;
use p2a_ports::ApprovalActor;
use p2a_schema::{fingerprint_full, fingerprint_topology};

use crate::dto::{ApiError, CreateFromSampleRequestDto, API_CONTRACT_VERSION};
use crate::routes::{server_join_error, unix_now_secs};
use crate::state::ServerState;

/// `POST /api/v1/documents/from-sample` — Creates or resets a local SQLite document from a built-in AWS template or Blank Canvas.
pub async fn create_from_sample_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<CreateFromSampleRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let outcome = tokio::task::spawn_blocking(move || {
        let ws = services.workspace();
        services.samples.create_from_sample(
            &ws,
            CreateFromSampleRequest {
                sample_id: req.sample_id,
                document_id: req.document_id,
                title: req.title,
            },
            &ApprovalActor::WebUser,
            now,
        )
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let topo_fp = fingerprint_topology(&outcome.document).unwrap_or_default();
    let full_fp = fingerprint_full(&outcome.document).unwrap_or_default();
    state.emit_event(
        "document_created",
        serde_json::json!({
            "document_id": outcome.summary.id,
            "revision": outcome.summary.document_revision
        }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": outcome.document,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": outcome.summary,
        "version": outcome.version,
        "validation": outcome.rendered.validation,
        "layouts": outcome.rendered.layouts,
        "is_example": outcome.is_example
    })))
}

/// `POST /api/v1/documents/{id}/reset-sample` — Resets an example document cleanly back to its original pristine template.
pub async fn reset_sample_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let outcome = tokio::task::spawn_blocking(move || {
        let ws = services.workspace();
        services
            .samples
            .reset_example_document(&ws, &doc_id, &ApprovalActor::WebUser, now)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let topo_fp = fingerprint_topology(&outcome.document).unwrap_or_default();
    let full_fp = fingerprint_full(&outcome.document).unwrap_or_default();
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": outcome.document,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": outcome.summary,
        "version": outcome.version,
        "validation": outcome.rendered.validation,
        "layouts": outcome.rendered.layouts,
        "reset": true
    })))
}

/// `POST /api/v1/documents/{id}/save-copy` — Clones an example or project into a new persistent user project.
pub async fn save_copy_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(doc_id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let outcome = tokio::task::spawn_blocking(move || {
        let ws = services.workspace();
        services
            .samples
            .save_document_copy(&ws, &doc_id, &ApprovalActor::WebUser, now)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let topo_fp = fingerprint_topology(&outcome.document).unwrap_or_default();
    let full_fp = fingerprint_full(&outcome.document).unwrap_or_default();
    state.emit_event(
        "document_created",
        serde_json::json!({
            "document_id": outcome.summary.id,
            "revision": outcome.summary.document_revision
        }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": outcome.document,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": outcome.summary,
        "version": outcome.version,
        "validation": outcome.rendered.validation,
        "layouts": outcome.rendered.layouts
    })))
}
