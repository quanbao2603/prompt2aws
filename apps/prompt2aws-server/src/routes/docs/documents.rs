//! Document CRUD, layout rendering, layout override patching, and manual topology patching routes.

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use p2a_application::{
    ApplicationError, ApplyTopologyPatchWithApprovalRequest, RenderArchitectureRequest,
    SaveDocumentWithApprovalRequest,
};
use p2a_ports::ApprovalActor;
use p2a_schema::{fingerprint_full, fingerprint_topology};

use crate::dto::{
    resolve_delete_document_inputs, ApiError, ApplyLayoutPatchRequestDto,
    ApplyTopologyPatchRequestDto, DeleteApprovalRequestDto, DeleteApprovalResponseDto,
    DeleteDocumentQuery, SaveDocumentRequestDto, API_CONTRACT_VERSION,
};
use crate::runtime_support::{doc_not_found_error, server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::{AppFacadeState, SseEventHub};

pub async fn list_documents_handler(
    State(app): State<AppFacadeState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let docs = tokio::task::spawn_blocking(move || services.document_queries().list_documents())
        .await
        .map_err(server_join_error)?
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "documents": docs
    })))
}

pub async fn get_document_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let doc = tokio::task::spawn_blocking(move || services.document_queries().get_document(&id))
        .await
        .map_err(server_join_error)?
        .map_err(ApiError::from_app)?
        .ok_or_else(doc_not_found_error)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": doc
    })))
}

/// `POST /api/v1/documents/{id}/delete-approval` — Mints a one-time HMAC `ApprovalToken` for deleting `{id}` at `expected_document_revision`.
pub async fn request_delete_approval_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<DeleteApprovalRequestDto>,
) -> Result<Json<DeleteApprovalResponseDto>, ApiError> {
    let services = app.services_arc();
    let now = unix_now_secs();
    let challenge = tokio::task::spawn_blocking(move || {
        services
            .document_commands()
            .request_delete_document_approval(
                &id,
                req.expected_document_revision,
                ApprovalActor::WebUser,
                now,
            )
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    Ok(Json(DeleteApprovalResponseDto {
        api_version: API_CONTRACT_VERSION.to_string(),
        proposal_id: challenge.proposal_id,
        approval_token: challenge.approval_token,
        topology_fingerprint: challenge.topology_fingerprint,
        expires_at_epoch_secs: challenge.expires_at_epoch_secs,
    }))
}

/// `DELETE /api/v1/documents/{id}` — Deletes a persisted document atomically after CAS + HMAC approval token verification.
pub async fn delete_document_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<DeleteDocumentQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (expected_revision, approval_token) = resolve_delete_document_inputs(q, &headers, &body)?;
    let Some(token) = approval_token else {
        return Err(ApiError::new(
            StatusCode::PRECONDITION_REQUIRED,
            "APP_APPROVAL_REQUIRED",
            "explicit approval token is required to delete document",
            false,
        ));
    };

    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let now = unix_now_secs();
    let deleted = tokio::task::spawn_blocking(move || {
        let deleted = services.document_commands().delete_document_approved(
            expected_revision,
            &id,
            &ApprovalActor::WebUser,
            Some(&token),
            now,
        )?;
        sse_blocking.record_internal_doc_revision(&deleted.id, deleted.document_revision);
        Ok::<_, ApplicationError>(deleted)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    sse_hub.emit_event(
        "document_deleted",
        serde_json::json!({
            "document_id": deleted.id,
            "revision": deleted.document_revision
        }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "deleted": deleted
    })))
}

pub async fn save_document_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    Json(req): Json<SaveDocumentRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let now = unix_now_secs();
    let (summary, version) = tokio::task::spawn_blocking(move || {
        let (summary, version) = services
            .document_commands()
            .save_document_with_approval(SaveDocumentWithApprovalRequest {
                expected_revision: req.expected_document_revision,
                doc: &req.document,
                actor: &ApprovalActor::WebUser,
                summary: req.summary.as_deref().unwrap_or("Saved from local canvas"),
                approve_destructive: req.approve_destructive,
                approval_token: req.approval_token.as_ref(),
                now_epoch_secs: now,
            })
            .map_err(ApiError::from_app)?;
        sse_blocking.record_internal_doc_revision(&summary.id, summary.document_revision);
        Ok::<_, ApiError>((summary, version))
    })
    .await
    .map_err(server_join_error)??;

    sse_hub.emit_event(
        "document_saved",
        serde_json::json!({ "document_id": summary.id, "revision": summary.document_revision }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": summary,
        "version": version
    })))
}

#[derive(Debug, Default, serde::Deserialize)]
pub struct LayoutDocumentQuery {
    #[serde(default)]
    pub page_id: Option<String>,
}

pub async fn layout_document_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<LayoutDocumentQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let page_id = q
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let services = app.services_arc();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let rendered = tokio::task::spawn_blocking(move || {
        let Some(doc) = services.document_queries().get_document(&id)? else {
            return Ok(None);
        };
        if let Some(ref pid) = page_id {
            if !doc.pages.iter().any(|p| p.id == *pid) {
                return Err(ApplicationError::PageNotFound {
                    page_id: pid.clone(),
                });
            }
        }
        let res = services.render_export().render_architecture(
            &doc,
            &RenderArchitectureRequest {
                page_id,
                ..Default::default()
            },
            cancel.as_ref(),
        )?;
        Ok(Some((doc, res)))
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let Some((doc, res)) = rendered else {
        return Err(doc_not_found_error());
    };

    let topo_fp = fingerprint_topology(&doc).unwrap_or_default();
    let full_fp = fingerprint_full(&doc).unwrap_or_default();

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document_revision": doc.document_revision,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "document": doc,
        "validation": res.validation,
        "layouts": res.layouts
    })))
}

pub async fn apply_layout_patch_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ApplyLayoutPatchRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let now = unix_now_secs();
    let (applied, layout) = tokio::task::spawn_blocking(move || {
        let res = services.document_commands().apply_layout_command(
            &id,
            req.expected_document_revision,
            &req.patch,
            &ApprovalActor::WebUser,
            now,
        )?;
        sse_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        let rendered = services.render_export().render_architecture(
            &res.document,
            &RenderArchitectureRequest {
                page_id: Some(req.patch.target_page_id.clone()),
                ..Default::default()
            },
            cancel.as_ref(),
        )?;
        Ok((res, rendered))
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let topo_fp = fingerprint_topology(&applied.document).unwrap_or_default();
    let full_fp = fingerprint_full(&applied.document).unwrap_or_default();
    sse_hub.emit_event(
        "layout_updated",
        serde_json::json!({
            "document_id": applied.summary.id,
            "revision": applied.summary.document_revision
        }),
    );
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": applied.document,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": applied.summary,
        "version": applied.version,
        "layouts": layout.layouts
    })))
}

/// `POST /api/v1/documents/{id}/topology-patch` — Applies a manual semantic `TopologyPatch` via `AppServices` CAS + live validator.
pub async fn apply_topology_patch_handler(
    State(app): State<AppFacadeState>,
    State(sse_hub): State<SseEventHub>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ApplyTopologyPatchRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let sse_blocking = sse_hub.clone();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let now = unix_now_secs();
    let (applied, layout) = tokio::task::spawn_blocking(move || {
        let res = services
            .document_commands()
            .apply_topology_patch_with_approval(ApplyTopologyPatchWithApprovalRequest {
                document_id: &id,
                expected_revision: req.expected_document_revision,
                patch: &req.patch,
                actor: &ApprovalActor::CanvasUser,
                approve_destructive: req.approve_destructive,
                approval_token: req.approval_token.as_ref(),
                now_epoch_secs: now,
            })
            .map_err(ApiError::from_app)?;
        sse_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        let layout = services
            .render_export()
            .render_architecture(
                &res.document,
                &RenderArchitectureRequest {
                    page_id: Some(req.patch.target_page_id.clone()),
                    ..Default::default()
                },
                cancel.as_ref(),
            )
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>((res, layout))
    })
    .await
    .map_err(server_join_error)??;

    let topo_fp = fingerprint_topology(&applied.document).unwrap_or_default();
    let full_fp = fingerprint_full(&applied.document).unwrap_or_default();
    sse_hub.emit_event(
        "topology_updated",
        serde_json::json!({
            "document_id": applied.summary.id,
            "revision": applied.summary.document_revision,
            "topology_fingerprint": applied.summary.topology_fingerprint
        }),
    );

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "document": applied.document,
        "topology_fingerprint": topo_fp,
        "full_fingerprint": full_fp,
        "summary": applied.summary,
        "version": applied.version,
        "validation": applied.validation,
        "layouts": layout.layouts
    })))
}
