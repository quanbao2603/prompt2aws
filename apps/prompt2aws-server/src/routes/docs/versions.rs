//! Version history listing, logical Undo/Redo, and approval-gated version restore routes (`W-P0-6`).

use axum::extract::{Path as AxumPath, State};
use axum::Json;
use p2a_application::{
    AppServices, RenderArchitectureRequest, RenderArchitectureResult,
    RestoreVersionWithApprovalRequest, UndoRedoResult,
};
use p2a_ports::{
    ApprovalActor, ApprovalToken, CancellationCheck, DocumentHistoryState, DocumentSummary,
};
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};
use serde::Deserialize;

use crate::dto::{ApiError, HistoryCursorDto, API_CONTRACT_VERSION};
use crate::runtime_support::{server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::{AppFacadeState, SseEventHub};

#[derive(Debug, Deserialize)]
pub struct RestoreVersionWithLayoutDto {
    pub expected_document_revision: u64,
    #[serde(default)]
    pub approved: bool,
    #[serde(default)]
    pub approval_token: Option<ApprovalToken>,
    #[serde(default)]
    pub active_page_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UndoRedoWithLayoutDto {
    pub expected_document_revision: u64,
    #[serde(default)]
    pub approval_token: Option<ApprovalToken>,
    #[serde(default)]
    pub active_page_id: Option<String>,
}

fn resolve_target_page_id(
    doc: &ArchitectureDocument,
    active_page_id: Option<&str>,
) -> Option<String> {
    let requested = active_page_id
        .map(str::trim)
        .filter(|s| !s.is_empty() && doc.pages.iter().any(|p| p.id == *s))
        .map(str::to_string);
    requested.or_else(|| doc.pages.first().map(|p| p.id.clone()))
}

fn render_active_page_layouts(
    services: &AppServices,
    doc: &ArchitectureDocument,
    active_page_id: Option<&str>,
    cancel: &dyn CancellationCheck,
) -> Result<(RenderArchitectureResult, String, String), ApiError> {
    let page_id = resolve_target_page_id(doc, active_page_id);
    let rendered = services
        .render_export()
        .render_architecture(
            doc,
            &RenderArchitectureRequest {
                page_id,
                ..Default::default()
            },
            cancel,
        )
        .map_err(ApiError::from_app)?;
    let topo_fp = fingerprint_topology(doc).unwrap_or_default();
    let full_fp = fingerprint_full(doc).unwrap_or_default();
    Ok((rendered, topo_fp, full_fp))
}

fn history_cursor_dto(h: &DocumentHistoryState) -> HistoryCursorDto {
    HistoryCursorDto {
        current_version_id: h.current_version_id.clone(),
        can_undo: h.can_undo,
        can_redo: h.can_redo,
        redo_count: h.redo_count,
    }
}

pub async fn list_versions_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let history =
        tokio::task::spawn_blocking(move || services.version_history().get_history_state(&id))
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
    State(app): State<AppFacadeState>,
    AxumPath((id, vid)): AxumPath<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let diff =
        tokio::task::spawn_blocking(move || services.version_history().get_version_diff(&id, &vid))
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
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath((id, vid)): AxumPath<(String, String)>,
    Json(req): Json<RestoreVersionWithLayoutDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let now = unix_now_secs();
    let (restored, rendered, topo_fp, full_fp, summary) = tokio::task::spawn_blocking(move || {
        let restored = services
            .version_history()
            .restore_version_with_approval(RestoreVersionWithApprovalRequest {
                document_id: &id,
                version_id: &vid,
                expected_revision: req.expected_document_revision,
                actor: &ApprovalActor::WebUser,
                approved: req.approved,
                approval_token: req.approval_token.as_ref(),
                now_epoch_secs: now,
            })
            .map_err(ApiError::from_app)?;
        sse_blocking.record_internal_doc_revision(
            &restored.document.meta.id,
            restored.document.document_revision,
        );
        let (rendered, topo_fp, full_fp) = render_active_page_layouts(
            &services,
            &restored.document,
            req.active_page_id.as_deref(),
            cancel.as_ref(),
        )?;
        let summary: Option<DocumentSummary> = services
            .document_queries()
            .list_documents()
            .map_err(ApiError::from_app)?
            .into_iter()
            .find(|d| d.id == restored.document.meta.id);
        Ok::<_, ApiError>((restored, rendered, topo_fp, full_fp, summary))
    })
    .await
    .map_err(server_join_error)??;

    sse_hub.emit_event(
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
        "target_version_revision": restored.target_version_revision,
        "layouts": rendered.layouts,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": summary
    })))
}

fn undo_redo_json(
    res: &UndoRedoResult,
    rendered: &RenderArchitectureResult,
    topo_fp: &str,
    full_fp: &str,
) -> serde_json::Value {
    serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": res.document,
        "summary": res.summary,
        "target_version_id": res.target_version_id,
        "target_version_revision": res.target_version_revision,
        "history_cursor": history_cursor_dto(&res.history),
        "layouts": rendered.layouts,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp
    })
}

pub async fn undo_document_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UndoRedoWithLayoutDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let now = unix_now_secs();
    let (res, rendered, topo_fp, full_fp) = tokio::task::spawn_blocking(move || {
        let out = services
            .version_history()
            .undo_document(
                &id,
                req.expected_document_revision,
                &ApprovalActor::WebUser,
                req.approval_token.as_ref(),
                now,
            )
            .map_err(ApiError::from_app)?;
        sse_blocking
            .record_internal_doc_revision(&out.document.meta.id, out.document.document_revision);
        let (rendered, topo_fp, full_fp) = render_active_page_layouts(
            &services,
            &out.document,
            req.active_page_id.as_deref(),
            cancel.as_ref(),
        )?;
        Ok::<_, ApiError>((out, rendered, topo_fp, full_fp))
    })
    .await
    .map_err(server_join_error)??;

    sse_hub.emit_event(
        "document_undone",
        serde_json::json!({
            "document_id": res.document.meta.id,
            "revision": res.document.document_revision,
            "target_version_id": res.target_version_id,
            "target_version_revision": res.target_version_revision
        }),
    );
    Ok(Json(undo_redo_json(&res, &rendered, &topo_fp, &full_fp)))
}

pub async fn redo_document_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UndoRedoWithLayoutDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let now = unix_now_secs();
    let (res, rendered, topo_fp, full_fp) = tokio::task::spawn_blocking(move || {
        let out = services
            .version_history()
            .redo_document(
                &id,
                req.expected_document_revision,
                &ApprovalActor::WebUser,
                req.approval_token.as_ref(),
                now,
            )
            .map_err(ApiError::from_app)?;
        sse_blocking
            .record_internal_doc_revision(&out.document.meta.id, out.document.document_revision);
        let (rendered, topo_fp, full_fp) = render_active_page_layouts(
            &services,
            &out.document,
            req.active_page_id.as_deref(),
            cancel.as_ref(),
        )?;
        Ok::<_, ApiError>((out, rendered, topo_fp, full_fp))
    })
    .await
    .map_err(server_join_error)??;

    sse_hub.emit_event(
        "document_redone",
        serde_json::json!({
            "document_id": res.document.meta.id,
            "revision": res.document.document_revision,
            "target_version_id": res.target_version_id,
            "target_version_revision": res.target_version_revision
        }),
    );
    Ok(Json(undo_redo_json(&res, &rendered, &topo_fp, &full_fp)))
}
