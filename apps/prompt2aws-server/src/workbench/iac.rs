//! Offline deterministic Terraform HCL baseline and offline AWS cost estimation routes.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::Json;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::routes::{doc_not_found_error, server_join_error};
use crate::state::ServerState;

/// `GET /api/v1/documents/{id}/workbench/terraform` — Pure offline deterministic HCL baseline preview.
pub async fn workbench_terraform_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let bundle = tokio::task::spawn_blocking(move || {
        let Some(doc) = services
            .workspace()
            .open_document(&id)
            .map_err(ApiError::from_app)?
        else {
            return Err(doc_not_found_error());
        };
        services
            .iac
            .generate_terraform_bundle(&doc, None, Default::default())
            .map_err(ApiError::from_app)
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "bundle": bundle
    })))
}

/// `GET /api/v1/documents/{id}/workbench/pricing` — Offline AWS cost estimate (never mutates doc).
pub async fn workbench_pricing_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let report = tokio::task::spawn_blocking(move || {
        let Some(doc) = services
            .workspace()
            .open_document(&id)
            .map_err(ApiError::from_app)?
        else {
            return Err(doc_not_found_error());
        };
        services
            .pricing
            .estimate_offline(&doc, None)
            .map_err(ApiError::from_app)
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "pricing": report
    })))
}
