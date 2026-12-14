//! Workspace-local Well-Architected waiver CRUD routes (`W-P2-1`).
//!
//! Security & consistency invariants:
//! - Strictly `WebUser`-only (enforced by `/api/v1` `security_guard`).
//! - Persists ONLY to `.prompt2aws/mcp-policy.yaml` -> `governance.default_waivers_file`
//!   via `ServerState` atomic symlink-safe FS + `WorkspaceLeasePort` (zero parallel DB table).
//! - Requires explicit human `confirmed: true`; `approved_by` is non-signature audit metadata only.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use p2a_application::PolicyWaiver;
use p2a_ports::ApprovalActor;
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::middleware::generate_random_nonce;
use crate::routes::{server_join_error, unix_now_secs};
use crate::state::ServerState;

#[derive(Debug, Deserialize)]
pub struct UpsertWaiverRequestDto {
    #[serde(default)]
    pub waiver_id: Option<String>,
    pub finding_id: String,
    pub reason: String,
    pub owner: String,
    pub expires_at_epoch_secs: u64,
    #[serde(default)]
    pub approved_by: Option<String>,
    #[serde(default)]
    pub source_revision: u64,
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default, alias = "confirm")]
    pub confirmed: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct DeleteWaiverQuery {
    #[serde(default, alias = "confirmed")]
    pub confirm: bool,
    #[serde(default)]
    pub document_id: Option<String>,
}

fn require_confirmation(confirmed: bool) -> Result<(), ApiError> {
    if !confirmed {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "CONFIRMATION_REQUIRED",
            "explicit human confirmation (confirmed=true) is required to mutate workspace waivers",
            false,
        ));
    }
    Ok(())
}

fn rng_nonce() -> Result<String, ApiError> {
    generate_random_nonce().map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SECURITY_RNG_ERROR",
            err,
            false,
        )
    })
}

/// Mountable `/workspace/waivers*` router (`WebUser`-only behind `/api/v1` `security_guard`).
pub fn waiver_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route(
            "/workspace/waivers",
            get(list_workspace_waivers_handler).post(create_workspace_waiver_handler),
        )
        .route(
            "/workspace/waivers/{wid}",
            put(update_workspace_waiver_handler).delete(delete_workspace_waiver_handler),
        )
}

/// `GET /api/v1/workspace/waivers` — Lists waivers from `governance.default_waivers_file`.
pub async fn list_workspace_waivers_handler(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let payload = tokio::task::spawn_blocking(move || {
        let snap = state.load_workspace_waivers_snapshot()?;
        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "configured": snap.configured,
            "default_waivers_file": snap.default_waivers_file,
            "file_exists": snap.file_exists,
            "waivers": snap.waivers,
        }))
    })
    .await
    .map_err(server_join_error)??;
    Ok(Json(payload))
}

/// `POST /api/v1/workspace/waivers` — Creates a workspace policy waiver atomically after confirmation.
pub async fn create_workspace_waiver_handler(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<UpsertWaiverRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_confirmation(req.confirmed)?;
    let now = unix_now_secs();
    let nonce = rng_nonce()?;
    let short_nonce: String = nonce.chars().take(10).collect();
    let waiver_id = req
        .waiver_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("wvr_{short_nonce}"));
    let approved_by = req
        .approved_by
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("web_user")
        .to_string();
    let new_waiver = PolicyWaiver {
        waiver_id: waiver_id.clone(),
        finding_id: req.finding_id.trim().to_string(),
        reason: req.reason.trim().to_string(),
        owner: req.owner.trim().to_string(),
        created_at_epoch_secs: now,
        expires_at_epoch_secs: req.expires_at_epoch_secs,
        approved_by: approved_by.clone(),
        source_revision: req.source_revision,
    };

    let doc_id = req.document_id.clone();
    let payload = tokio::task::spawn_blocking(move || {
        let mut inserted = new_waiver.clone();
        let (rel_path, waivers) = state.mutate_workspace_waivers(now, &nonce, |list| {
            list.push(new_waiver);
            Ok(())
        })?;
        if let Some(saved) = waivers.iter().find(|w| w.waiver_id == waiver_id) {
            inserted = saved.clone();
        }
        state
            .services
            .record_audit_event(
                doc_id.as_deref(),
                &ApprovalActor::WebUser,
                "waiver_create",
                "ok",
                serde_json::json!({
                    "waiver_id": inserted.waiver_id,
                    "finding_id": inserted.finding_id,
                    "expires_at_epoch_secs": inserted.expires_at_epoch_secs,
                    "source_revision": inserted.source_revision,
                    "approved_by_metadata": inserted.approved_by,
                    "approved_by_is_signature": false,
                    "waivers_file": rel_path,
                }),
                now,
            )
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "configured": true,
            "default_waivers_file": rel_path,
            "file_exists": true,
            "waiver": inserted,
            "waivers": waivers,
        }))
    })
    .await
    .map_err(server_join_error)??;
    Ok(Json(payload))
}

/// `PUT /api/v1/workspace/waivers/{wid}` — Updates an existing workspace waiver atomically.
pub async fn update_workspace_waiver_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(wid): AxumPath<String>,
    Json(req): Json<UpsertWaiverRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_confirmation(req.confirmed)?;
    let now = unix_now_secs();
    let nonce = rng_nonce()?;
    let target_id = wid.trim().to_string();
    let doc_id = req.document_id.clone();

    let payload = tokio::task::spawn_blocking(move || {
        let mut updated_opt = None;
        let (rel_path, waivers) = state.mutate_workspace_waivers(now, &nonce, |list| {
            let Some(item) = list.iter_mut().find(|w| w.waiver_id == target_id) else {
                return Err(ApiError::new(
                    StatusCode::NOT_FOUND,
                    "WAIVER_NOT_FOUND",
                    format!("waiver '{target_id}' not found"),
                    false,
                ));
            };
            item.finding_id = req.finding_id.trim().to_string();
            item.reason = req.reason.trim().to_string();
            item.owner = req.owner.trim().to_string();
            item.expires_at_epoch_secs = req.expires_at_epoch_secs;
            item.source_revision = req.source_revision;
            if let Some(ab) = req
                .approved_by
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                item.approved_by = ab.to_string();
            }
            updated_opt = Some(item.clone());
            Ok(())
        })?;
        let updated = waivers
            .iter()
            .find(|w| w.waiver_id == target_id)
            .cloned()
            .or(updated_opt);
        if let Some(ref w) = updated {
            state
                .services
                .record_audit_event(
                    doc_id.as_deref(),
                    &ApprovalActor::WebUser,
                    "waiver_update",
                    "ok",
                    serde_json::json!({
                        "waiver_id": w.waiver_id,
                        "finding_id": w.finding_id,
                        "expires_at_epoch_secs": w.expires_at_epoch_secs,
                        "source_revision": w.source_revision,
                        "approved_by_metadata": w.approved_by,
                        "approved_by_is_signature": false,
                        "waivers_file": rel_path,
                    }),
                    now,
                )
                .map_err(ApiError::from_app)?;
        }
        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "configured": true,
            "default_waivers_file": rel_path,
            "file_exists": true,
            "waiver": updated,
            "waivers": waivers,
        }))
    })
    .await
    .map_err(server_join_error)??;
    Ok(Json(payload))
}

/// `DELETE /api/v1/workspace/waivers/{wid}` — Deletes a workspace waiver atomically after confirmation.
pub async fn delete_workspace_waiver_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(wid): AxumPath<String>,
    Query(q): Query<DeleteWaiverQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_confirmation(q.confirm)?;
    let now = unix_now_secs();
    let nonce = rng_nonce()?;
    let target_id = wid.trim().to_string();
    let doc_id = q.document_id.clone();

    let payload = tokio::task::spawn_blocking(move || {
        let mut removed = None;
        let (rel_path, waivers) = state.mutate_workspace_waivers(now, &nonce, |list| {
            let Some(pos) = list.iter().position(|w| w.waiver_id == target_id) else {
                return Err(ApiError::new(
                    StatusCode::NOT_FOUND,
                    "WAIVER_NOT_FOUND",
                    format!("waiver '{target_id}' not found"),
                    false,
                ));
            };
            removed = Some(list.remove(pos));
            Ok(())
        })?;
        if let Some(ref w) = removed {
            state
                .services
                .record_audit_event(
                    doc_id.as_deref(),
                    &ApprovalActor::WebUser,
                    "waiver_delete",
                    "ok",
                    serde_json::json!({
                        "waiver_id": w.waiver_id,
                        "finding_id": w.finding_id,
                        "expires_at_epoch_secs": w.expires_at_epoch_secs,
                        "source_revision": w.source_revision,
                        "approved_by_metadata": w.approved_by,
                        "approved_by_is_signature": false,
                        "waivers_file": rel_path,
                    }),
                    now,
                )
                .map_err(ApiError::from_app)?;
        }
        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "configured": true,
            "default_waivers_file": rel_path,
            "file_exists": true,
            "deleted_waiver_id": target_id,
            "waivers": waivers,
        }))
    })
    .await
    .map_err(server_join_error)??;
    Ok(Json(payload))
}
