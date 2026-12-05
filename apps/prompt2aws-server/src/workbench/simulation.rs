//! Bounded deterministic local discrete-event simulation workbench route.

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_ports::NeverCancelled;
use p2a_schema::profiles::SimulationMode;

use crate::dto::{ApiError, SimulateRequestDto, API_CONTRACT_VERSION};
use crate::routes::{doc_not_found_error, server_join_error};
use crate::state::ServerState;

/// `POST /api/v1/documents/{id}/workbench/simulate` — Bounded deterministic local discrete-event simulation.
pub async fn workbench_simulate_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<SimulateRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let services = Arc::clone(&state.services);
    let outcome = tokio::task::spawn_blocking(move || {
        let Some(doc) = services
            .workspace()
            .open_document(&id)
            .map_err(ApiError::from_app)?
        else {
            return Err(doc_not_found_error());
        };
        let cfg = serde_json::from_value(serde_json::json!({
            "page_id": req.page_id,
            "seed": req.seed.unwrap_or(42),
            "initial_requests": req.initial_requests.unwrap_or(200).clamp(1, 50_000),
            "max_events": req.max_events.unwrap_or(50_000).clamp(1, 500_000),
            "mode": SimulationMode::Pure,
        }))
        .map_err(|err| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "SIMULATION_ERROR",
                err.to_string(),
                false,
            )
        })?;
        services
            .simulation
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
