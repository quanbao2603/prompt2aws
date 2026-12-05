//! Offline deterministic Terraform HCL baseline and offline AWS cost estimation routes.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{ApplicationError, IacTargetFormat};
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::routes::{doc_not_found_error, server_join_error};
use crate::state::ServerState;

#[derive(Debug, Default, Deserialize)]
pub struct WorkbenchIacQuery {
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
}

fn parse_iac_target_format(raw: Option<&str>) -> Result<IacTargetFormat, ApiError> {
    match raw
        .unwrap_or("terraform")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "" | "terraform" | "tf" => Ok(IacTargetFormat::Terraform),
        "cloudformation" | "cfn" | "cfn_yaml" => Ok(IacTargetFormat::CloudFormation),
        "cdk" | "cdk_typescript" | "cdk_ts" => Ok(IacTargetFormat::CdkTypeScript),
        other => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "IAC_UNSUPPORTED_FORMAT",
            format!("unsupported IaC format '{other}' (expected terraform|cloudformation|cdk)"),
            false,
        )),
    }
}

/// `GET /api/v1/documents/{id}/workbench/terraform` — Pure offline deterministic IaC starter preview.
pub async fn workbench_terraform_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<WorkbenchIacQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let format = parse_iac_target_format(q.format.as_deref())?;
    let page_id = q
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let services = Arc::clone(&state.services);
    let bundle = tokio::task::spawn_blocking(move || {
        let Some(doc) = services
            .workspace()
            .open_document(&id)
            .map_err(ApiError::from_app)?
        else {
            return Err(doc_not_found_error());
        };
        if let Some(ref pid) = page_id {
            if !doc.pages.iter().any(|p| p.id == *pid) {
                return Err(ApiError::from_app(ApplicationError::PageNotFound {
                    page_id: pid.clone(),
                }));
            }
        }
        services
            .iac
            .generate_iac_bundle(&doc, page_id.as_deref(), format, Default::default())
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
