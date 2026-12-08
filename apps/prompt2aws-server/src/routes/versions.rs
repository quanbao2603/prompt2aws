//! Version history listing and approval-gated version restore routes.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::Json;
use p2a_application::UndoRedoResult;
use p2a_ports::{ApprovalActor, DocumentHistoryState};

use crate::dto::{
    ApiError, HistoryCursorDto, RestoreVersionRequestDto, UndoRedoRequestDto, API_CONTRACT_VERSION,
};
use crate::routes::{server_join_error, unix_now_secs};
use crate::state::ServerState;

fn history_cursor_dto(h: &DocumentHistoryState) -> HistoryCursorDto {
    HistoryCursorDto {
        current_version_id: h.current_version_id.clone(),
        can_undo: h.can_undo,
        can_redo: h.can_redo,
        redo_count: h.redo_count,
    }
}

pub async fn list_versions_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let history = tokio::task::spawn_blocking(move || services.get_history_state(&id))
        .await
        .map_err(server_join_error)?
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "versions": history.versions,
        "history_cursor": history_cursor_dto(&history)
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

pub async fn restore_version_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath((id, vid)): AxumPath<(String, String)>,
    Json(req): Json<RestoreVersionRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let restored = tokio::task::spawn_blocking(move || {
        let restored = services
            .restore_version_with_approval(
                &id,
                &vid,
                req.expected_document_revision,
                &ApprovalActor::WebUser,
                req.approved,
                req.approval_token.as_ref(),
                now,
            )
            .map_err(ApiError::from_app)?;
        state_blocking.record_internal_doc_revision(
            &restored.document.meta.id,
            restored.document.document_revision,
        );
        Ok::<_, ApiError>(restored)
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

fn undo_redo_json(res: &UndoRedoResult) -> serde_json::Value {
    serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": res.document,
        "summary": res.summary,
        "target_version_id": res.target_version_id,
        "target_version_revision": res.target_version_revision,
        "history_cursor": history_cursor_dto(&res.history)
    })
}

pub async fn undo_document_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UndoRedoRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let res = tokio::task::spawn_blocking(move || {
        let out = services
            .undo_document(
                &id,
                req.expected_document_revision,
                &ApprovalActor::WebUser,
                req.approval_token.as_ref(),
                now,
            )
            .map_err(ApiError::from_app)?;
        state_blocking
            .record_internal_doc_revision(&out.document.meta.id, out.document.document_revision);
        Ok::<_, ApiError>(out)
    })
    .await
    .map_err(server_join_error)??;

    state.emit_event(
        "document_undone",
        serde_json::json!({
            "document_id": res.document.meta.id,
            "revision": res.document.document_revision,
            "target_version_id": res.target_version_id,
            "target_version_revision": res.target_version_revision
        }),
    );
    Ok(Json(undo_redo_json(&res)))
}

pub async fn redo_document_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UndoRedoRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let res = tokio::task::spawn_blocking(move || {
        let out = services
            .redo_document(
                &id,
                req.expected_document_revision,
                &ApprovalActor::WebUser,
                req.approval_token.as_ref(),
                now,
            )
            .map_err(ApiError::from_app)?;
        state_blocking
            .record_internal_doc_revision(&out.document.meta.id, out.document.document_revision);
        Ok::<_, ApiError>(out)
    })
    .await
    .map_err(server_join_error)??;

    state.emit_event(
        "document_redone",
        serde_json::json!({
            "document_id": res.document.meta.id,
            "revision": res.document.document_revision,
            "target_version_id": res.target_version_id,
            "target_version_revision": res.target_version_revision
        }),
    );
    Ok(Json(undo_redo_json(&res)))
}
