//! Version history listing and approval-gated version restore routes.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{AppServices, WorkspaceDocumentService};
use p2a_ports::{ApprovalAction, ApprovalActor, ApprovalToken};
use p2a_schema::fingerprint_topology;

use crate::dto::{ApiError, RestoreVersionRequestDto, API_CONTRACT_VERSION};
use crate::middleware::generate_random_nonce;
use crate::routes::{doc_not_found_error, server_join_error, unix_now_secs};
use crate::state::ServerState;

pub async fn list_versions_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let versions = tokio::task::spawn_blocking(move || services.workspace().list_versions(&id))
        .await
        .map_err(server_join_error)?
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "versions": versions
    })))
}

pub async fn version_diff_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath((id, vid)): AxumPath<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let diff = tokio::task::spawn_blocking(move || {
        services
            .workspace()
            .diff_version_against_live(&id, &vid, services.catalog.as_ref())
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document_id": diff.document_id,
        "live_revision": diff.live_revision,
        "version_id": diff.version_id,
        "version_revision": diff.version_revision,
        "summary": diff.summary,
        "pages": diff.pages,
        "snapshot_document": diff.snapshot_document,
        "page_layouts": diff.page_layouts,
        "layout_unavailable_reason": diff.layout_unavailable_reason
    })))
}

fn resolve_restore_approval_token(
    services: &AppServices,
    doc_id: &str,
    version_id: &str,
    expected_revision: u64,
    supplied_token: Option<ApprovalToken>,
    live_fp: &str,
    now: u64,
) -> Result<ApprovalToken, ApiError> {
    if let Some(supplied) = supplied_token {
        return Ok(supplied);
    }
    let nonce = generate_random_nonce().map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SECURITY_RNG_ERROR",
            err,
            false,
        )
    })?;
    WorkspaceDocumentService::issue_signed_action_token(
        version_id,
        ApprovalAction::RestoreVersion,
        ApprovalActor::WebUser,
        doc_id,
        expected_revision,
        live_fp,
        now,
        300,
        nonce,
        services.approval_verifier.as_ref(),
    )
    .map_err(ApiError::from_app)
}

pub async fn restore_version_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath((id, vid)): AxumPath<(String, String)>,
    Json(req): Json<RestoreVersionRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !req.approved && req.approval_token.is_none() {
        return Err(ApiError::new(
            StatusCode::PRECONDITION_REQUIRED,
            "APP_APPROVAL_REQUIRED",
            "explicit human approval is required to restore a historical version",
            false,
        ));
    }

    let services = Arc::clone(&state.services);
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let restored = tokio::task::spawn_blocking(move || {
        let ws = services.workspace();
        let Some(live_doc) = ws.open_document(&id).map_err(ApiError::from_app)? else {
            return Err(doc_not_found_error());
        };
        let live_fp = fingerprint_topology(&live_doc).map_err(|err| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "FINGERPRINT_ERROR",
                err.to_string(),
                false,
            )
        })?;
        let approval_token = resolve_restore_approval_token(
            &services,
            &id,
            &vid,
            req.expected_document_revision,
            req.approval_token,
            &live_fp,
            now,
        )?;
        let restored = ws
            .restore_version(
                &id,
                &vid,
                req.expected_document_revision,
                &ApprovalActor::WebUser,
                &approval_token,
                services.approval_verifier.as_ref(),
                now,
            )
            .map_err(ApiError::from_app)?;
        state_blocking.record_internal_doc_revision(
            &restored.document.meta.id,
            restored.document.document_revision,
        );
        Ok(restored)
    })
    .await
    .map_err(server_join_error)??;

    state.emit_event(
        "version_restored",
        serde_json::json!({
            "document_id": restored.document.meta.id,
            "revision": restored.document.document_revision,
            "target_version_revision": restored.target_version_revision
        }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": restored.document,
        "version": restored.version,
        "target_version_revision": restored.target_version_revision
    })))
}
