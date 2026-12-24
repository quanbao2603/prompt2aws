//! Bounded deterministic local discrete-event simulation workbench route.

use axum::extract::{Path as AxumPath, State};
use axum::Json;
use p2a_application::{build_simulation_config, ApplicationError, SimulationConfigInput};
use p2a_ports::NeverCancelled;

use crate::dto::{ApiError, SimulateRequestDto, API_CONTRACT_VERSION};
use crate::runtime_support::{doc_not_found_error, server_join_error};
use crate::state::AppFacadeState;

/// `POST /api/v1/documents/{id}/workbench/simulate` — Bounded deterministic local discrete-event simulation.
pub async fn workbench_simulate_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<SimulateRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let page_id = req
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let cfg = build_simulation_config(SimulationConfigInput {
        page_id: page_id.clone(),
        seed: req.seed,
        initial_requests: req.initial_requests,
        max_events: req.max_events,
        target_rps: req.target_rps,
        burst_multiplier: req.burst_multiplier,
        include_control_flow: req.include_control_flow.unwrap_or(false),
        routing_mode: req.routing_mode,
        node_overrides: req.node_overrides.unwrap_or_default(),
    })
    .map_err(ApiError::from_app)?;

    let services = app.services_arc();
    let outcome = tokio::task::spawn_blocking(move || {
        let Some(doc) = services
            .document_queries()
            .get_document(&id)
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
            .governance_drift()
            .simulate_architecture(&doc, &cfg, Default::default(), &NeverCancelled)
            .map_err(ApiError::from_app)
    })
    .await
    .map_err(server_join_error)??;

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "simulation": outcome.run,
        "provenance": outcome.provenance
    })))
}
