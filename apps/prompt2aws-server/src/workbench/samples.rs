//! Built-in AWS sample creation, example reset, and copy-to-project routes.

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::CreateFromSampleRequest;
use p2a_ports::ApprovalActor;
use p2a_schema::{fingerprint_full, fingerprint_topology};

use crate::dto::{ApiError, CreateFromSampleRequestDto, SaveCopyRequestDto, API_CONTRACT_VERSION};
use crate::runtime_support::{server_join_error, unix_now_secs};
use crate::state::{AppFacadeState, SseEventHub};

/// `GET /api/v1/samples` — Lists all 50 curated AWS templates with metadata, counts, and primary icons.
pub async fn list_samples_handler(State(app): State<AppFacadeState>) -> Json<serde_json::Value> {
    let services = app.services_arc();
    let samples = services.document_queries().list_sample_templates();
    Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "samples": samples
    }))
}

/// `POST /api/v1/documents/from-sample` — Creates or resets a local SQLite document from a built-in AWS template or Blank Canvas.
pub async fn create_from_sample_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    Json(req): Json<CreateFromSampleRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let now = unix_now_secs();
    let outcome = tokio::task::spawn_blocking(move || {
        let outcome = services.document_commands().create_from_sample(
            CreateFromSampleRequest {
                sample_id: req.sample_id,
                document_id: req.document_id,
                title: req.title,
            },
            &ApprovalActor::WebUser,
            now,
        )?;
        sse_blocking
            .record_internal_doc_revision(&outcome.summary.id, outcome.summary.document_revision);
        Ok::<_, p2a_application::ApplicationError>(outcome)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let topo_fp = fingerprint_topology(&outcome.document).unwrap_or_default();
    let full_fp = fingerprint_full(&outcome.document).unwrap_or_default();
    sse_hub.emit_event(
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
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(doc_id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let now = unix_now_secs();
    let outcome = tokio::task::spawn_blocking(move || {
        let outcome = services.document_commands().reset_example_document(
            &doc_id,
            &ApprovalActor::WebUser,
            now,
        )?;
        sse_hub
            .record_internal_doc_revision(&outcome.summary.id, outcome.summary.document_revision);
        Ok::<_, p2a_application::ApplicationError>(outcome)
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
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(doc_id): AxumPath<String>,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    let req: SaveCopyRequestDto = if body.iter().all(|b| b.is_ascii_whitespace()) {
        SaveCopyRequestDto::default()
    } else {
        serde_json::from_slice(&body).map_err(|err| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_INPUT",
                format!("invalid save-copy request JSON: {err}"),
                false,
            )
        })?
    };
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let now = unix_now_secs();
    let outcome = tokio::task::spawn_blocking(move || {
        let outcome = services.document_commands().save_document_copy(
            &doc_id,
            req.title.as_deref(),
            &ApprovalActor::WebUser,
            now,
        )?;
        sse_blocking
            .record_internal_doc_revision(&outcome.summary.id, outcome.summary.document_revision);
        Ok::<_, p2a_application::ApplicationError>(outcome)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let topo_fp = fingerprint_topology(&outcome.document).unwrap_or_default();
    let full_fp = fingerprint_full(&outcome.document).unwrap_or_default();
    sse_hub.emit_event(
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
