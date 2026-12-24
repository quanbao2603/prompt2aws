//! Workspace-local Well-Architected waiver CRUD routes delegating to `WaiverService` (`W-P2-1`, `S2-7`).
//!
//! Security & consistency invariants:
//! - Strictly `WebUser`-only (enforced by `/api/v1` `security_guard`).
//! - Persists ONLY to `.prompt2aws/mcp-policy.yaml` -> `governance.default_waivers_file`
//!   via `WaiverService` (`WorkspaceWaiverPort` + `WorkspaceLeasePort`).
//! - Requires explicit human `confirmed: true`; `approved_by` is non-signature audit metadata only.

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use p2a_application::{ConfiguredWaiverCreateRequest, UpdateWaiverRequest};
use p2a_ports::ApprovalActor;
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::runtime_support::{server_join_error, unix_now_secs};
use crate::state::{AppFacadeState, ServerState};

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

/// Mountable `/workspace/waivers*` router (`WebUser`-only behind `/api/v1` `security_guard`).
pub fn waiver_routes() -> Router<ServerState> {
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
    State(app): State<AppFacadeState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let payload = tokio::task::spawn_blocking(move || {
        let snap = app.load_workspace_waivers_snapshot()?;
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
    State(app): State<AppFacadeState>,
    Json(req): Json<UpsertWaiverRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_confirmation(req.confirmed)?;
    let now = unix_now_secs();
    let approved_by = req
        .approved_by
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("web_user")
        .to_string();

    let payload = tokio::task::spawn_blocking(move || {
        let _ = app.resolve_workspace_policy_spec()?;
        let out = app
            .governance_drift()
            .waivers()
            .create_configured_waiver(ConfiguredWaiverCreateRequest {
                waiver_id: req.waiver_id,
                finding_id: req.finding_id.trim().to_string(),
                reason: req.reason.trim().to_string(),
                owner: req.owner.trim().to_string(),
                approved_by: Some(approved_by),
                expires_at_epoch_secs: req.expires_at_epoch_secs,
                source_revision: req.source_revision,
                document_id: req.document_id,
                actor: ApprovalActor::WebUser,
                now_epoch_secs: now,
            })
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "configured": true,
            "default_waivers_file": out.default_waivers_file,
            "file_exists": true,
            "waiver": out.waiver,
            "waivers": out.waivers,
        }))
    })
    .await
    .map_err(server_join_error)??;
    Ok(Json(payload))
}

/// `PUT /api/v1/workspace/waivers/{wid}` — Updates an existing workspace waiver atomically.
pub async fn update_workspace_waiver_handler(
    State(app): State<AppFacadeState>,
    AxumPath(wid): AxumPath<String>,
    Json(req): Json<UpsertWaiverRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_confirmation(req.confirmed)?;
    let now = unix_now_secs();
    let target_id = wid.trim().to_string();

    let payload = tokio::task::spawn_blocking(move || {
        let _ = app.resolve_workspace_policy_spec()?;
        let out = app
            .governance_drift()
            .waivers()
            .update_waiver(UpdateWaiverRequest {
                rel_path: None,
                require_configured: true,
                waiver_id: target_id,
                finding_id: req.finding_id.trim().to_string(),
                reason: req.reason.trim().to_string(),
                owner: req.owner.trim().to_string(),
                approved_by: req.approved_by,
                expires_at_epoch_secs: req.expires_at_epoch_secs,
                source_revision: req.source_revision,
                document_id: req.document_id,
                actor: ApprovalActor::WebUser,
                now_epoch_secs: now,
            })
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "configured": true,
            "default_waivers_file": out.default_waivers_file,
            "file_exists": true,
            "waiver": out.waiver,
            "waivers": out.waivers,
        }))
    })
    .await
    .map_err(server_join_error)??;
    Ok(Json(payload))
}

/// `DELETE /api/v1/workspace/waivers/{wid}` — Deletes a workspace waiver atomically after confirmation.
pub async fn delete_workspace_waiver_handler(
    State(app): State<AppFacadeState>,
    AxumPath(wid): AxumPath<String>,
    Query(q): Query<DeleteWaiverQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_confirmation(q.confirm)?;
    let now = unix_now_secs();
    let target_id = wid.trim().to_string();

    let payload = tokio::task::spawn_blocking(move || {
        let _ = app.resolve_workspace_policy_spec()?;
        let out = app
            .governance_drift()
            .waivers()
            .remove_configured_waiver(
                &target_id,
                q.document_id.as_deref(),
                &ApprovalActor::WebUser,
                now,
            )
            .map_err(ApiError::from_app)?;
        Ok::<_, ApiError>(serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "configured": true,
            "default_waivers_file": out.default_waivers_file,
            "file_exists": true,
            "deleted_waiver_id": target_id,
            "waivers": out.waivers,
        }))
    })
    .await
    .map_err(server_join_error)??;
    Ok(Json(payload))
}
