//! Workbench AWS cost estimation routes: offline, What-If, live online AWS Price List API,
//! official bulk pricing sync, and dynamic pricing catalog metadata (Waves P1 & P2).

use std::collections::BTreeMap;

use axum::extract::{Path as AxumPath, Query, State};
use axum::Json;
use p2a_application::{
    evaluate_budget_against_pricing, resolve_effective_monthly_budget_usd, PricingEstimateOptions,
    PricingWhatIfNodeOverride, WorkloadPreset,
};
use p2a_ports::BulkPricingSyncRequest;
use serde::Deserialize;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::runtime_support::{doc_not_found_error, server_join_error, CancelOnDrop};
use crate::state::AppFacadeState;

#[derive(Debug, Default, Deserialize)]
pub struct WorkbenchPricingQuery {
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default, alias = "monthly_budget_usd")]
    pub budget: Option<f64>,
    #[serde(default)]
    pub workload_preset: Option<String>,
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
    pub workload_preset: Option<String>,
    #[serde(default)]
    pub overrides: BTreeMap<String, PricingWhatIfNodeOverride>,
}

#[derive(Debug, Default, Deserialize)]
pub struct LivePricingRequestDto {
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default, alias = "monthly_budget_usd")]
    pub budget: Option<f64>,
    #[serde(default)]
    pub workload_preset: Option<String>,
    #[serde(default)]
    pub overrides: BTreeMap<String, PricingWhatIfNodeOverride>,
    #[serde(default)]
    pub force_refresh: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct PricingSyncRequestDto {
    #[serde(default)]
    pub regions: Vec<String>,
    #[serde(default)]
    pub services: Vec<String>,
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub only_missing: bool,
}

fn parse_workload_preset(raw: Option<&str>) -> WorkloadPreset {
    WorkloadPreset::from_str_opt(raw)
}

/// `GET /api/v1/documents/{id}/workbench/pricing` — Page-aware offline AWS cost estimate (never mutates doc).
pub async fn workbench_pricing_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<WorkbenchPricingQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let opts = PricingEstimateOptions {
        region: q.region,
        page_id: q.page_id,
        what_if_overrides: BTreeMap::new(),
        workload_preset: parse_workload_preset(q.workload_preset.as_deref()),
        force_refresh: false,
    };
    run_pricing_what_if(app, id, opts, q.budget, false).await
}

/// `POST /api/v1/documents/{id}/workbench/pricing` — RAM-only What-If offline pricing (never mutates doc).
pub async fn workbench_pricing_what_if_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<PricingWhatIfRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let opts = PricingEstimateOptions {
        region: req.region,
        page_id: req.page_id,
        what_if_overrides: req.overrides,
        workload_preset: parse_workload_preset(req.workload_preset.as_deref()),
        force_refresh: false,
    };
    run_pricing_what_if(app, id, opts, req.budget, true).await
}

/// `POST /api/v1/documents/{id}/workbench/pricing/live` — Live AWS Price List API pricing
/// supporting profile/region selection, What-If overrides, SQLite v9 cache, and Force Refresh.
pub async fn workbench_pricing_live_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<LivePricingRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cancel_guard = CancelOnDrop::new();
    let opts = PricingEstimateOptions {
        region: req.region,
        page_id: req.page_id,
        what_if_overrides: req.overrides,
        workload_preset: parse_workload_preset(req.workload_preset.as_deref()),
        force_refresh: req.force_refresh,
    };
    let services = app.services_arc();
    let app_for_policy = app.clone();
    let id_for_load = id.clone();
    let request_budget = req.budget;
    let (effective_budget, doc) = tokio::task::spawn_blocking(move || {
        let policy_budget = app_for_policy.resolve_policy_budget_usd()?;
        let effective_budget = resolve_effective_monthly_budget_usd(policy_budget, request_budget)
            .map_err(ApiError::from_app)?;
        let Some(doc) = services
            .document_queries()
            .get_document(&id_for_load)
            .map_err(ApiError::from_app)?
        else {
            return Err(doc_not_found_error());
        };
        Ok::<_, ApiError>((effective_budget, doc))
    })
    .await
    .map_err(server_join_error)??;
    let profile = req
        .profile
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty());
    let outcome = app
        .services_arc()
        .cloud_pricing()
        .estimate_online_cost_with_profile(&doc, &opts, profile, cancel_guard.flag())
        .await
        .map_err(ApiError::from_app)?;
    let budget_eval = evaluate_budget_against_pricing(&outcome.report, effective_budget);

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "pricing": outcome.report,
        "offline_baseline": outcome.offline_baseline,
        "discrepancy": outcome.discrepancy,
        "live_quoted_nodes": outcome.live_quoted_nodes,
        "fallback_nodes": outcome.fallback_nodes,
        "budget_evaluation": budget_eval,
        "effective_monthly_budget_usd": budget_eval.effective_monthly_budget_usd,
        "estimate_status": budget_eval.estimate_status,
        "monthly_budget_estimate_enforced": budget_eval.monthly_budget_estimate_enforced,
        "monthly_budget_enforced": budget_eval.monthly_budget_enforced
    })))
}

/// `POST /api/v1/pricing/sync` — Sync official AWS Public Bulk Price List into local offline cache.
pub async fn pricing_sync_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<PricingSyncRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cancel_guard = CancelOnDrop::new();
    let services = app.services_arc();
    let mut request = BulkPricingSyncRequest {
        regions: req.regions,
        services: req.services,
        base_url_override: None,
    };
    let mut document_scoped_empty = false;
    if request.services.is_empty() {
        if let Some(document_id) = req.document_id {
            let services_for_plan = app.services_arc();
            let service_codes = tokio::task::spawn_blocking(move || {
                let Some(doc) = services_for_plan
                    .document_queries()
                    .get_document(&document_id)
                    .map_err(ApiError::from_app)?
                else {
                    return Err(doc_not_found_error());
                };
                Ok::<_, ApiError>(
                    services_for_plan
                        .cloud_pricing()
                        .aws_service_codes_for_document(&doc),
                )
            })
            .await
            .map_err(server_join_error)??;
            if service_codes.is_empty() {
                document_scoped_empty = true;
            } else {
                request.services = service_codes;
            }
        }
    }
    let result = if req.only_missing || document_scoped_empty {
        services
            .cloud_pricing()
            .sync_official_bulk_pricing_if_missing(
                request,
                document_scoped_empty,
                cancel_guard.flag(),
            )
            .await
    } else {
        services
            .cloud_pricing()
            .sync_official_bulk_pricing(request, cancel_guard.flag())
            .await
    }
    .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "sync": result
    })))
}

/// `GET /api/v1/pricing/catalog` — Read-only pricing catalog metadata & dynamic SKU hints.
pub async fn pricing_catalog_handler(
    State(app): State<AppFacadeState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let metadata =
        tokio::task::spawn_blocking(move || services.cloud_pricing().pricing_catalog_metadata())
            .await
            .map_err(server_join_error)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "catalog": metadata
    })))
}

async fn run_pricing_what_if(
    app: AppFacadeState,
    id: String,
    opts: PricingEstimateOptions,
    request_budget: Option<f64>,
    what_if_mode: bool,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = app.services_arc();
    let app_for_policy = app.clone();
    let (report, budget_eval) = tokio::task::spawn_blocking(move || {
        let policy_budget = app_for_policy.resolve_policy_budget_usd()?;
        let effective_budget = resolve_effective_monthly_budget_usd(policy_budget, request_budget)
            .map_err(ApiError::from_app)?;
        let Some(doc) = services
            .document_queries()
            .get_document(&id)
            .map_err(ApiError::from_app)?
        else {
            return Err(doc_not_found_error());
        };
        let report = services
            .cloud_pricing()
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
