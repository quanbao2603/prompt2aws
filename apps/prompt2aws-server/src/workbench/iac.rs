//! Offline deterministic Terraform HCL baseline and offline AWS cost estimation routes.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{
    evaluate_budget_against_pricing, resolve_effective_monthly_budget_usd, ApplicationError,
    IacTargetFormat, PricingEstimateOptions, PricingWhatIfNodeOverride,
};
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

#[derive(Debug, Default, Deserialize)]
pub struct WorkbenchPricingQuery {
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default, alias = "monthly_budget_usd")]
    pub budget: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
pub struct PricingWhatIfRequestDto {
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default, alias = "monthly_budget_usd")]
    pub budget: Option<f64>,
    #[serde(default)]
    pub overrides: BTreeMap<String, PricingWhatIfNodeOverride>,
}

/// `GET /api/v1/documents/{id}/workbench/pricing` — Page-aware offline AWS cost estimate (never mutates doc).
pub async fn workbench_pricing_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<WorkbenchPricingQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let opts = PricingEstimateOptions {
        region: q.region,
        page_id: q.page_id,
        what_if_overrides: BTreeMap::new(),
    };
    run_pricing_what_if(state, id, opts, q.budget, false).await
}

/// `POST /api/v1/documents/{id}/workbench/pricing` — RAM-only What-If offline pricing (never mutates doc).
pub async fn workbench_pricing_what_if_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<PricingWhatIfRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let opts = PricingEstimateOptions {
        region: req.region,
        page_id: req.page_id,
        what_if_overrides: req.overrides,
    };
    run_pricing_what_if(state, id, opts, req.budget, true).await
}

async fn run_pricing_what_if(
    state: Arc<ServerState>,
    id: String,
    opts: PricingEstimateOptions,
    request_budget: Option<f64>,
    what_if_mode: bool,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let state_for_policy = Arc::clone(&state);
    let (report, budget_eval) = tokio::task::spawn_blocking(move || {
        let policy_budget = state_for_policy.resolve_policy_budget_usd()?;
        let effective_budget = resolve_effective_monthly_budget_usd(policy_budget, request_budget)
            .map_err(ApiError::from_app)?;
        let Some(doc) = services
            .workspace()
            .open_document(&id)
            .map_err(ApiError::from_app)?
        else {
            return Err(doc_not_found_error());
        };
        let report = services
            .pricing
            .estimate_offline_with_options(&doc, &opts)
            .map_err(ApiError::from_app)?;
        let budget_eval = evaluate_budget_against_pricing(&report, effective_budget);
        Ok((report, budget_eval))
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "what_if_mode": what_if_mode,
        "pricing": report,
        "budget_evaluation": budget_eval,
        "effective_monthly_budget_usd": budget_eval.effective_monthly_budget_usd,
        "estimate_status": budget_eval.estimate_status,
        "monthly_budget_estimate_enforced": budget_eval.monthly_budget_estimate_enforced,
        "monthly_budget_enforced": budget_eval.monthly_budget_enforced
    })))
}
