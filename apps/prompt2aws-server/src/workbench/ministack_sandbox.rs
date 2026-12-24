//! Thin Axum HTTP handlers for the strictly loopback-confined MiniStack local sandbox
//! (plan, deploy, teardown, interactive console, hybrid simulation).

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{
    normalize_ministack_target, ApplicationError, HybridSimulationRequest, MiniStackDeployReport,
    MiniStackPlanReport, SimulationProvenance,
};
use p2a_ports::ministack_sandbox::{
    SandboxConsoleRequest, SandboxConsoleResponse, SandboxProbeOutcome, SandboxServiceKind,
};
use p2a_schema::profiles::SimulationRun;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::runtime_support::{doc_not_found_error, server_join_error, CancelOnDrop};
use crate::state::AppFacadeState;

#[derive(Debug, Default, Deserialize)]
pub struct MiniStackDocRequestDto {
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct MiniStackHybridRequestDto {
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub seed: Option<u64>,
    #[serde(default)]
    pub initial_requests: Option<u32>,
    #[serde(default)]
    pub max_events: Option<u64>,
    #[serde(default)]
    pub node_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct MiniStackConsoleRequestDto {
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    pub service_kind: SandboxServiceKind,
    pub resource_name: String,
    pub action: String,
    #[serde(default)]
    pub payload: Value,
}

#[derive(Debug, Serialize)]
pub struct MiniStackHybridResponseDto {
    pub api_version: &'static str,
    pub probes: Vec<SandboxProbeOutcome>,
    pub simulation: SimulationRun,
    pub provenance: SimulationProvenance,
}

fn normalize_endpoint_and_region(
    app: &AppFacadeState,
    endpoint: Option<String>,
    region: Option<String>,
) -> Result<(String, String), ApiError> {
    let (raw_endpoint, region) = normalize_ministack_target(endpoint.as_deref(), region.as_deref());
    let validated_endpoint = app
        .services_arc()
        .cloud_pricing()
        .validate_loopback_http_endpoint(&raw_endpoint)
        .map_err(ApiError::from_app)?;
    Ok((validated_endpoint, region))
}

/// `POST /api/v1/documents/{id}/ministack/plan` — Maps diagram nodes to local MiniStack sandbox resources.
pub async fn ministack_plan_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<MiniStackDocRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let page_id = req
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let services = app.services_arc();
    let report: MiniStackPlanReport = tokio::task::spawn_blocking(move || {
        let Some(doc) = services
            .document_queries()
            .get_document(&id)
            .map_err(ApiError::from_app)?
        else {
            return Err(doc_not_found_error());
        };
        services
            .cloud_pricing()
            .plan_ministack_sandbox(&doc, page_id.as_deref())
            .map_err(ApiError::from_app)
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "plan": report
    })))
}

/// `POST /api/v1/documents/{id}/ministack/deploy` — Idempotently deploys supported nodes to local MiniStack.
pub async fn ministack_deploy_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<MiniStackDocRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (endpoint, region) = normalize_endpoint_and_region(&app, req.endpoint, req.region)?;
    let page_id = req
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let services = app.services_arc();
    let doc = tokio::task::spawn_blocking(move || {
        services
            .document_queries()
            .get_document(&id)
            .map_err(ApiError::from_app)?
            .ok_or_else(doc_not_found_error)
    })
    .await
    .map_err(server_join_error)??;

    let cancel = CancelOnDrop::new();
    let report: MiniStackDeployReport = app
        .services_arc()
        .cloud_pricing()
        .deploy_ministack_sandbox(&doc, page_id.as_deref(), &endpoint, &region, cancel.flag())
        .await
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "deploy": report
    })))
}

/// `POST /api/v1/documents/{id}/ministack/teardown` — Tears down supported nodes from local MiniStack.
pub async fn ministack_teardown_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<MiniStackDocRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (endpoint, region) = normalize_endpoint_and_region(&app, req.endpoint, req.region)?;
    let page_id = req
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let services = app.services_arc();
    let doc = tokio::task::spawn_blocking(move || {
        services
            .document_queries()
            .get_document(&id)
            .map_err(ApiError::from_app)?
            .ok_or_else(doc_not_found_error)
    })
    .await
    .map_err(server_join_error)??;

    let cancel = CancelOnDrop::new();
    let report: MiniStackDeployReport = app
        .services_arc()
        .cloud_pricing()
        .teardown_ministack_sandbox(&doc, page_id.as_deref(), &endpoint, &region, cancel.flag())
        .await
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "teardown": report
    })))
}

/// `POST /api/v1/documents/{id}/ministack/simulate-hybrid` — Probes local MiniStack resources and
/// runs hybrid bounded discrete-event simulation with measured loopback latency overrides.
pub async fn ministack_simulate_hybrid_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<MiniStackHybridRequestDto>,
) -> Result<Json<MiniStackHybridResponseDto>, ApiError> {
    let (endpoint, region) = normalize_endpoint_and_region(&app, req.endpoint, req.region)?;
    let page_id = req
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let services = app.services_arc();
    let doc = tokio::task::spawn_blocking(move || {
        services
            .document_queries()
            .get_document(&id)
            .map_err(ApiError::from_app)?
            .ok_or_else(doc_not_found_error)
    })
    .await
    .map_err(server_join_error)??;

    let cancel = CancelOnDrop::new();
    let outcome = app
        .services_arc()
        .cloud_pricing()
        .simulate_hybrid_with_ministack(
            &doc,
            &HybridSimulationRequest {
                page_id,
                endpoint,
                region,
                seed: req.seed,
                initial_requests: req.initial_requests,
                max_events: req.max_events,
                node_ids: req.node_ids,
            },
            cancel.flag(),
        )
        .await
        .map_err(ApiError::from_app)?;

    Ok(Json(MiniStackHybridResponseDto {
        api_version: API_CONTRACT_VERSION,
        probes: outcome.probes,
        simulation: outcome.simulation,
        provenance: outcome.provenance,
    }))
}

/// `POST /api/v1/ministack/console` — Executes an interactive Mini-Console action against local MiniStack.
pub async fn ministack_console_handler(
    State(app): State<AppFacadeState>,
    Json(req): Json<MiniStackConsoleRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (endpoint, region) = normalize_endpoint_and_region(&app, req.endpoint, req.region)?;
    if req.resource_name.trim().is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_INPUT",
            "resource_name must not be empty".to_string(),
            false,
        ));
    }
    if !req.service_kind.has_console() {
        return Err(ApiError::from_app(ApplicationError::InvalidInput {
            code: "UNSUPPORTED_SERVICE",
            message: format!(
                "Mini-Console is not available for service '{}'",
                req.service_kind.as_str()
            ),
        }));
    }
    let cancel = CancelOnDrop::new();
    let resp: SandboxConsoleResponse = app
        .services_arc()
        .cloud_pricing()
        .execute_ministack_console(
            &SandboxConsoleRequest {
                endpoint,
                region,
                service_kind: req.service_kind,
                resource_name: req.resource_name,
                action: req.action,
                payload: req.payload,
            },
            cancel.flag(),
        )
        .await
        .map_err(ApiError::from_app)?;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "result": resp
    })))
}
