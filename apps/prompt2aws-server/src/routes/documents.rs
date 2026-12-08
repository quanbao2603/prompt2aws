//! Document CRUD, layout rendering, layout override patching, and manual topology patching routes.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use p2a_application::{
    AppServices, ApplicationError, RenderArchitectureRequest, WorkspaceDocumentService,
};
use p2a_ports::{ApprovalAction, ApprovalActor, ApprovalToken, NeverCancelled};
use p2a_schema::{
    fingerprint_full, fingerprint_topology, ArchitecturePage, Topology, TopologyOperation,
    TopologyPatch,
};

use super::documents_replace::resolve_save_approval_token;
use crate::dto::{
    resolve_delete_document_inputs, ApiError, ApplyLayoutPatchRequestDto,
    ApplyTopologyPatchRequestDto, DeleteApprovalRequestDto, DeleteApprovalResponseDto,
    DeleteDocumentQuery, SaveDocumentRequestDto, API_CONTRACT_VERSION,
};
use crate::middleware::generate_random_nonce;
use crate::routes::{doc_not_found_error, server_join_error, unix_now_secs};
use crate::state::ServerState;

pub async fn list_documents_handler(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let docs = tokio::task::spawn_blocking(move || services.workspace().list_documents())
        .await
        .map_err(server_join_error)?
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "documents": docs
    })))
}

pub async fn get_document_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let doc = tokio::task::spawn_blocking(move || services.workspace().open_document(&id))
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
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<DeleteApprovalRequestDto>,
) -> Result<Json<DeleteApprovalResponseDto>, ApiError> {
    let nonce = generate_random_nonce().map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SECURITY_RNG_ERROR",
            err,
            false,
        )
    })?;
    let services = Arc::clone(&state.services);
    let now = unix_now_secs();
    let challenge = tokio::task::spawn_blocking(move || {
        services.workspace().request_delete_document_approval(
            &id,
            req.expected_document_revision,
            ApprovalActor::WebUser,
            nonce,
            services.approval_verifier.as_ref(),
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
    State(state): State<Arc<ServerState>>,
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

    let services = Arc::clone(&state.services);
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let deleted = tokio::task::spawn_blocking(move || {
        let deleted = services.workspace().delete_document_approved(
            expected_revision,
            &id,
            &ApprovalActor::WebUser,
            Some(&token),
            services.approval_verifier.as_ref(),
            now,
        )?;
        state_blocking.record_internal_doc_revision(&deleted.id, deleted.document_revision);
        Ok::<_, ApplicationError>(deleted)
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    state.emit_event(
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
    State(state): State<Arc<ServerState>>,
    Json(req): Json<SaveDocumentRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let (summary, version) = tokio::task::spawn_blocking(move || {
        let ws = services.workspace();
        let token = resolve_save_approval_token(
            &services,
            &ws,
            req.expected_document_revision,
            &req.document,
            req.approve_destructive,
            req.approval_token,
            now,
        )?;
        let catalog_snap = services.catalog.snapshot();
        let (summary, version) = ws
            .save_document(
                req.expected_document_revision,
                &req.document,
                &catalog_snap,
                &ApprovalActor::WebUser,
                req.summary.as_deref().unwrap_or("Saved from local canvas"),
                token.as_ref(),
                services.approval_verifier.as_ref(),
                now,
            )
            .map_err(ApiError::from_app)?;
        state_blocking.record_internal_doc_revision(&summary.id, summary.document_revision);
        Ok::<_, ApiError>((summary, version))
    })
    .await
    .map_err(server_join_error)??;

    state.emit_event(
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
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<LayoutDocumentQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let page_id = q
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let services = Arc::clone(&state.services);
    let rendered = tokio::task::spawn_blocking(move || {
        let Some(doc) = services.workspace().open_document(&id)? else {
            return Ok(None);
        };
        if let Some(ref pid) = page_id {
            if !doc.pages.iter().any(|p| p.id == *pid) {
                return Err(ApplicationError::PageNotFound {
                    page_id: pid.clone(),
                });
            }
        }
        let res = services.render_architecture(
            &doc,
            &RenderArchitectureRequest {
                page_id,
                ..Default::default()
            },
            &NeverCancelled,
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
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ApplyLayoutPatchRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let (applied, layout) = tokio::task::spawn_blocking(move || {
        let res = services.workspace().apply_layout_command(
            &id,
            req.expected_document_revision,
            &req.patch,
            &ApprovalActor::WebUser,
            now,
        )?;
        state_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        let rendered = services.render_architecture(
            &res.document,
            &RenderArchitectureRequest {
                page_id: Some(req.patch.target_page_id.clone()),
                ..Default::default()
            },
            &NeverCancelled,
        )?;
        Ok((res, rendered))
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let topo_fp = fingerprint_topology(&applied.document).unwrap_or_default();
    let full_fp = fingerprint_full(&applied.document).unwrap_or_default();
    state.emit_event(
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

/// Determines which destructive delete `ApprovalAction` (if any) is required AND whether the
/// caller explicitly confirmed all destructive deletes in `patch` (via `cascade: true` or `approve_destructive`).
fn confirmed_destructive_delete_action(
    page: &ArchitecturePage,
    patch: &TopologyPatch,
    approve_destructive: bool,
) -> Option<ApprovalAction> {
    let mut needs_container_delete = false;
    let mut needs_node_delete = false;
    let mut all_confirmed = true;

    for op in &patch.operations {
        match op {
            TopologyOperation::DeleteContainer { id, cascade } => {
                if container_has_descendants(&page.topology, id) {
                    needs_container_delete = true;
                    if !(*cascade || approve_destructive) {
                        all_confirmed = false;
                    }
                }
            }
            TopologyOperation::DeleteNode { id, cascade } => {
                let has_edges = page
                    .topology
                    .edges
                    .iter()
                    .any(|e| e.from == *id || e.to == *id);
                if has_edges {
                    needs_node_delete = true;
                    if !(*cascade || approve_destructive) {
                        all_confirmed = false;
                    }
                }
            }
            _ => {}
        }
    }

    if !all_confirmed {
        return None;
    }
    if needs_container_delete {
        Some(ApprovalAction::DeleteContainerWithChildren)
    } else if needs_node_delete {
        Some(ApprovalAction::DeleteNodeWithEdges)
    } else {
        None
    }
}

fn container_has_descendants(topology: &Topology, root_id: &str) -> bool {
    let mut visited: BTreeSet<&str> = BTreeSet::new();
    let mut queue: Vec<&str> = vec![root_id];
    visited.insert(root_id);
    while let Some(cur) = queue.pop() {
        for c in &topology.containers {
            if c.parent.as_deref() == Some(cur) && visited.insert(c.id.as_str()) {
                return true;
            }
        }
        for n in &topology.nodes {
            if n.parent.as_deref() == Some(cur) {
                return true;
            }
        }
    }
    false
}

fn resolve_topology_approval_token(
    services: &AppServices,
    ws: &WorkspaceDocumentService<'_>,
    doc_id: &str,
    req: &ApplyTopologyPatchRequestDto,
    now: u64,
) -> Result<Option<ApprovalToken>, ApiError> {
    if let Some(supplied) = &req.approval_token {
        return Ok(Some(supplied.clone()));
    }
    let Some(live_doc) = ws.open_document(doc_id).map_err(ApiError::from_app)? else {
        return Ok(None);
    };
    let Some(target_page) = live_doc
        .pages
        .iter()
        .find(|p| p.id == req.patch.target_page_id)
    else {
        return Ok(None);
    };
    let Some(action) =
        confirmed_destructive_delete_action(target_page, &req.patch, req.approve_destructive)
    else {
        return Ok(None);
    };
    let nonce = generate_random_nonce().map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SECURITY_RNG_ERROR",
            err,
            false,
        )
    })?;
    let signed = WorkspaceDocumentService::issue_signed_action_token(
        &req.patch.source.request_id,
        action,
        ApprovalActor::CanvasUser,
        doc_id,
        req.expected_document_revision,
        &req.patch.base_topology_fingerprint,
        now,
        300,
        nonce,
        services.approval_verifier.as_ref(),
    )
    .map_err(ApiError::from_app)?;
    Ok(Some(signed))
}

/// `POST /api/v1/documents/{id}/topology-patch` — Applies a manual semantic `TopologyPatch` via `AppServices` CAS + live validator.
pub async fn apply_topology_patch_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ApplyTopologyPatchRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let state_blocking = Arc::clone(&state);
    let now = unix_now_secs();
    let (applied, layout) = tokio::task::spawn_blocking(move || {
        let ws = services.workspace();
        let approval_token = resolve_topology_approval_token(&services, &ws, &id, &req, now)?;
        let catalog_snap = services.catalog.snapshot();
        let res = ws
            .apply_topology_command(
                &id,
                req.expected_document_revision,
                &req.patch,
                &catalog_snap,
                &ApprovalActor::CanvasUser,
                approval_token.as_ref(),
                services.approval_verifier.as_ref(),
                now,
            )
            .map_err(ApiError::from_app)?;
        state_blocking.record_internal_doc_revision(&res.summary.id, res.summary.document_revision);
        let layout = services
            .render_architecture(
                &res.document,
                &RenderArchitectureRequest::default(),
                &NeverCancelled,
            )
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>((res, layout))
    })
    .await
    .map_err(server_join_error)??;

    let topo_fp = fingerprint_topology(&applied.document).unwrap_or_default();
    let full_fp = fingerprint_full(&applied.document).unwrap_or_default();
    state.emit_event(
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
