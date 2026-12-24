//! Thin HTTP handlers for AWS IAM Identity Center (SSO) OIDC Device Authorization login.

use axum::extract::State;
use axum::Json;
use p2a_ports::AwsSsoStartRequest;

use crate::dto::{
    ApiError, AwsSsoClearRequestDto, AwsSsoCredentialsRequestDto, AwsSsoPollRequestDto,
    AwsSsoRolesRequestDto, AwsSsoStartRequestDto, API_CONTRACT_VERSION,
};
use crate::runtime_support::{server_join_error, CancelOnDrop};
use crate::state::AppFacadeState;

/// `POST /api/v1/aws/sso/start` — Starts AWS SSO OIDC device authorization flow.
pub async fn aws_sso_start_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<AwsSsoStartRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let res = services
        .cloud_pricing()
        .start_aws_sso(
            AwsSsoStartRequest {
                start_url: req.start_url,
                sso_region: req.sso_region,
            },
            cancel.as_ref(),
        )
        .await
        .map_err(ApiError::from_app)?;
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "device": res
    })))
}

/// `POST /api/v1/aws/sso/poll` — Polls device authorization status and returns authorized accounts.
pub async fn aws_sso_poll_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<AwsSsoPollRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let outcome = services
        .cloud_pricing()
        .poll_aws_sso(req.device_session_id.trim(), cancel.as_ref())
        .await
        .map_err(ApiError::from_app)?;
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "outcome": outcome
    })))
}

/// `POST /api/v1/aws/sso/roles` — Lists IAM Identity Center roles for the selected account.
pub async fn aws_sso_roles_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<AwsSsoRolesRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let roles = services
        .cloud_pricing()
        .list_aws_sso_roles(
            req.device_session_id.trim(),
            req.account_id.trim(),
            cancel.as_ref(),
        )
        .await
        .map_err(ApiError::from_app)?;
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "roles": roles
    })))
}

/// `POST /api/v1/aws/sso/credentials` — Assumes SSO role and stores temporary credentials in RAM.
pub async fn aws_sso_credentials_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<AwsSsoCredentialsRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let grant = services
        .cloud_pricing()
        .assume_aws_sso_role(
            req.device_session_id.trim(),
            req.account_id.trim(),
            req.role_name.trim(),
            cancel.as_ref(),
        )
        .await
        .map_err(ApiError::from_app)?;
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "credentials": grant
    })))
}

/// `POST /api/v1/aws/sso/clear` — Clears RAM-only AWS SSO device/role session material.
pub async fn aws_sso_clear_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<AwsSsoClearRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    tokio::task::spawn_blocking(move || {
        services
            .cloud_pricing()
            .clear_aws_sso_session(req.session_id.trim());
    })
    .await
    .map_err(server_join_error)?;
    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "cleared": true
    })))
}
