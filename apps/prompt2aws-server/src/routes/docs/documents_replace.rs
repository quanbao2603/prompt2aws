//! Whole-document replacement preview/commit HTTP handlers & destructive save approval helper.

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_ports::ApprovalActor;

use super::documents::save_document_handler;
use crate::dto::{
    ApiError, ReplaceCommitRequestDto, ReplacePreviewRequestDto, SaveDocumentRequestDto,
    API_CONTRACT_VERSION,
};
use crate::runtime_support::{server_join_error, unix_now_secs};
use crate::state::{AppFacadeState, SseEventHub};

/// `POST /api/v1/documents/replace-preview` — Non-mutating validation + destructive diff preview.
pub async fn replace_preview_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<ReplacePreviewRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let now = unix_now_secs();
    let preview = tokio::task::spawn_blocking(move || {
        services.document_commands().preview_replace_document(
            req.expected_document_revision,
            &req.document,
            &ApprovalActor::WebUser,
            req.issue_approval_token,
            now,
        )
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "preview": preview
    })))
}

/// `POST /api/v1/documents/{id}/replace-commit` — Commits a validated whole-document replacement.
pub async fn replace_commit_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ReplaceCommitRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if req.document.meta.id != id {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_INPUT",
            format!(
                "path document id '{id}' does not match payload document.meta.id '{}'",
                req.document.meta.id
            ),
            false,
        ));
    }
    save_document_handler(
        State(app),
        State(sse_hub),
        Json(SaveDocumentRequestDto {
            expected_document_revision: req.expected_document_revision,
            summary: req.summary,
            document: req.document,
            approve_destructive: req.approve_destructive,
            approval_token: req.approval_token,
        }),
    )
    .await
}
