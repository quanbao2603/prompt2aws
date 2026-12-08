//! Whole-document replacement preview/commit HTTP handlers & destructive save approval helper.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{AppServices, ApplicationError, WorkspaceDocumentService};
use p2a_ports::{ApprovalActor, ApprovalToken};
use p2a_schema::ArchitectureDocument;

use super::documents::save_document_handler;
use crate::dto::{
    ApiError, ReplaceCommitRequestDto, ReplacePreviewRequestDto, SaveDocumentRequestDto,
    API_CONTRACT_VERSION,
};
use crate::middleware::generate_random_nonce;
use crate::routes::{server_join_error, unix_now_secs};
use crate::state::ServerState;

fn rng_api_error(err: String) -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "SECURITY_RNG_ERROR",
        err,
        false,
    )
}

pub(super) fn resolve_save_approval_token(
    services: &AppServices,
    ws: &WorkspaceDocumentService<'_>,
    req_rev: Option<u64>,
    doc: &ArchitectureDocument,
    approve_destructive: bool,
    supplied_token: Option<ApprovalToken>,
    now: u64,
) -> Result<Option<ApprovalToken>, ApiError> {
    if let Some(tok) = supplied_token {
        return Ok(Some(tok));
    }
    if !approve_destructive || req_rev.is_none() {
        return Ok(None);
    }
    let catalog_snap = services.catalog.snapshot();
    let nonce = generate_random_nonce().map_err(rng_api_error)?;
    let preview = ws
        .preview_replace_document(
            req_rev,
            doc,
            &catalog_snap,
            &ApprovalActor::WebUser,
            Some(nonce),
            services.approval_verifier.as_ref(),
            now,
        )
        .map_err(ApiError::from_app)?;
    if let Some(reason) = preview.approval_denied_reason {
        return Err(ApiError::from_app(ApplicationError::ApprovalRejected {
            reason,
        }));
    }
    Ok(preview.approval_token)
}

/// `POST /api/v1/documents/replace-preview` — Non-mutating validation + destructive diff preview.
pub async fn replace_preview_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<ReplacePreviewRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let nonce = if req.issue_approval_token {
        Some(generate_random_nonce().map_err(rng_api_error)?)
    } else {
        None
    };
    let preview = tokio::task::spawn_blocking(move || {
        let ws = services.workspace();
        let catalog_snap = services.catalog.snapshot();
        ws.preview_replace_document(
            req.expected_document_revision,
            &req.document,
            &catalog_snap,
            &ApprovalActor::WebUser,
            nonce,
            services.approval_verifier.as_ref(),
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
    State(state): State<Arc<ServerState>>,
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
        State(state),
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
