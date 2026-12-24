//! Self-update check, apply, and rollback routes (`/api/v1/system/update/*`, `v0.2.0`).
//!
//! Strictly thin HTTP adapters: zero filesystem/network/infrastructure imports and strictly
//! locked to the official GitHub repository (`allow_repo_override = false`).

use axum::extract::{Query, State};
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use p2a_ports::{ApprovalActor, NeverCancelled, ReleaseApplyRequest, ReleaseCheckRequest};
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::state::AppFacadeState;

#[derive(Debug, Default, Deserialize)]
pub struct UpdateCheckQuery {
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct UpdateApplyBody {
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub restart: Option<bool>,
    #[serde(default)]
    pub repo_override: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct UpdateRollbackBody {
    #[serde(default)]
    pub restart: Option<bool>,
}

fn with_no_store_json(status: StatusCode, payload: serde_json::Value) -> Response {
    let mut resp = (status, Json(payload)).into_response();
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn schedule_graceful_restart(app: AppFacadeState) {
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        app.request_graceful_restart();
    });
}

/// `GET /api/v1/system/update/check` — read-only check for latest official release.
pub async fn check_update_handler(
    State(app): State<AppFacadeState>,
    Query(query): Query<UpdateCheckQuery>,
) -> Result<Response, ApiError> {
    let req = ReleaseCheckRequest {
        force: query.force,
        repo_override: None,
    };
    let result = tokio::task::spawn_blocking(move || {
        let services = app.services_arc();
        let facade = services.workspace_policy();
        let Some(svc) = facade.release_update() else {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "UPDATE_NOT_CONFIGURED",
                "ReleaseUpdatePort is not configured in this runtime container",
                false,
            ));
        };
        svc.check_latest(&req, false, &NeverCancelled)
            .map_err(ApiError::from_app)
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "UPDATE_TASK_FAILED",
            format!("update check task failed: {err}"),
            false,
        )
    })??;

    Ok(with_no_store_json(
        StatusCode::OK,
        serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "result": result,
        }),
    ))
}

/// `POST /api/v1/system/update/apply` — download, SHA-256 verify, atomically swap binaries,
/// and optionally trigger a WAL-checkpointed graceful restart.
pub async fn apply_update_handler(
    State(app): State<AppFacadeState>,
    Json(body): Json<UpdateApplyBody>,
) -> Result<Response, ApiError> {
    let app_for_task = app.clone();
    let restart = body.restart.unwrap_or(true);
    let result = tokio::task::spawn_blocking(move || {
        let services = app_for_task.services_arc();
        let facade = services.workspace_policy();
        let Some(svc) = facade.release_update() else {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "UPDATE_NOT_CONFIGURED",
                "ReleaseUpdatePort is not configured in this runtime container",
                false,
            ));
        };
        let req = ReleaseApplyRequest {
            target_version: body.version,
            force: body.force,
            repo_override: body.repo_override,
        };
        svc.apply_update(&ApprovalActor::WebUser, &req, false, &NeverCancelled)
            .map_err(ApiError::from_app)
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "UPDATE_TASK_FAILED",
            format!("update apply task failed: {err}"),
            false,
        )
    })??;

    if restart {
        schedule_graceful_restart(app);
    }
    let status = if restart { "restarting" } else { "updated" };
    Ok(with_no_store_json(
        StatusCode::OK,
        serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "status": status,
            "restart_requested": restart,
            "result": result,
        }),
    ))
}

/// `POST /api/v1/system/update/rollback` — restore previously swapped binaries from `*.prev`.
pub async fn rollback_update_handler(
    State(app): State<AppFacadeState>,
    Json(body): Json<UpdateRollbackBody>,
) -> Result<Response, ApiError> {
    let app_for_task = app.clone();
    let restart = body.restart.unwrap_or(true);
    let result = tokio::task::spawn_blocking(move || {
        let services = app_for_task.services_arc();
        let facade = services.workspace_policy();
        let Some(svc) = facade.release_update() else {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "UPDATE_NOT_CONFIGURED",
                "ReleaseUpdatePort is not configured in this runtime container",
                false,
            ));
        };
        svc.rollback_update(&ApprovalActor::WebUser)
            .map_err(ApiError::from_app)
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "UPDATE_TASK_FAILED",
            format!("rollback task failed: {err}"),
            false,
        )
    })??;

    if restart {
        schedule_graceful_restart(app);
    }
    let status = if restart { "restarting" } else { "rolled_back" };
    Ok(with_no_store_json(
        StatusCode::OK,
        serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "status": status,
            "restart_requested": restart,
            "result": result,
        }),
    ))
}
