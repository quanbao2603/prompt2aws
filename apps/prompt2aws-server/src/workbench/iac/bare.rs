//! Offline deterministic Terraform HCL baseline routes.

use std::collections::BTreeMap;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{IacEmitOverrides, IacTargetFormat};
use serde::Deserialize;

use super::projection::load_and_project_iac_bundle;
use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::state::AppFacadeState;

#[derive(Debug, Default, Deserialize)]
pub struct WorkbenchIacQuery {
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub all_pages: Option<bool>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub project_name: Option<String>,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub provider_version: Option<String>,
    #[serde(default)]
    pub include_default_tags: Option<bool>,
    #[serde(default)]
    pub tags: Option<String>,
}

pub(crate) fn parse_tags_csv(raw: Option<&str>) -> BTreeMap<String, String> {
    let mut tags = BTreeMap::new();
    let Some(raw) = raw else {
        return tags;
    };
    for pair in raw.split(',') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if !key.is_empty() && !val.is_empty() {
            tags.insert(key.to_string(), val.to_string());
        }
    }
    tags
}

pub(crate) fn parse_emit_overrides(q: &WorkbenchIacQuery) -> Option<IacEmitOverrides> {
    let ov = IacEmitOverrides {
        project_name: q
            .project_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        region: q
            .region
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        environment: q
            .environment
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        provider_version: q
            .provider_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        include_default_tags: q.include_default_tags.unwrap_or(false),
        extra_tags: parse_tags_csv(q.tags.as_deref()),
    };
    if ov.is_empty() {
        None
    } else {
        Some(ov)
    }
}

pub(crate) fn parse_iac_target_format(raw: Option<&str>) -> Result<IacTargetFormat, ApiError> {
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
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<WorkbenchIacQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let overrides = parse_emit_overrides(&q);
    let format = parse_iac_target_format(q.format.as_deref())?;
    let all_pages = q.all_pages.unwrap_or(false);
    let page_id = q
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let bundle =
        load_and_project_iac_bundle(&app, id, page_id, all_pages, format, overrides).await?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "bundle": bundle
    })))
}
