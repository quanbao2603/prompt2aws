//! Bounded deterministic architecture simulation use-case service (`P0-6`, `P1-3`).
//!
//! Validates the document against the live `CatalogService` snapshot before invoking
//! `p2a_simulation::simulate_architecture_with_catalog` with cooperative cancellation and full provenance.
//! Pure core (zero OS, network, or runtime dependencies).

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_ports::CancellationCheck;
use p2a_schema::model::NodeSimProfile;
use p2a_schema::profiles::{SimulationMode, SimulationRun};
use p2a_schema::{fingerprint_topology, ArchitectureDocument, ValidationReport};
use p2a_simulation::{
    simulate_architecture_with_catalog, RoutingMode, SimulationConfig, SIMULATION_ENGINE_VERSION,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use crate::catalog_service::CatalogService;
use crate::ApplicationError;

/// Typed input for building a validated [`SimulationConfig`] without JSON round-trips.
#[derive(Debug, Clone, Default)]
pub struct SimulationConfigInput {
    pub page_id: Option<String>,
    pub seed: Option<u64>,
    pub initial_requests: Option<u32>,
    pub max_events: Option<u64>,
    pub target_rps: Option<f64>,
    pub burst_multiplier: Option<f64>,
    pub include_control_flow: bool,
    pub routing_mode: Option<String>,
    pub node_overrides: BTreeMap<String, NodeSimProfile>,
}

/// Parses a routing mode string (`fan_out` / `single_path` with optional hyphen alias).
pub fn parse_simulation_routing_mode(raw: Option<&str>) -> Result<RoutingMode, ApplicationError> {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("fan_out") | Some("fan-out") => Ok(RoutingMode::FanOut),
        Some("single_path") | Some("single-path") => Ok(RoutingMode::SinglePath),
        Some(other) => Err(ApplicationError::InvalidInput {
            code: "INVALID_SIM_CONFIG",
            message: format!("unsupported routing_mode '{other}' (expected fan_out|single_path)"),
        }),
    }
}

/// Validates typed simulation parameters and constructs a [`SimulationConfig`].
pub fn build_simulation_config(
    input: SimulationConfigInput,
) -> Result<SimulationConfig, ApplicationError> {
    if let Some(rps) = input.target_rps {
        if !rps.is_finite() || rps <= 0.0 {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_SIM_CONFIG",
                message: "target_rps must be a finite positive number".to_string(),
            });
        }
    }
    if let Some(burst) = input.burst_multiplier {
        if !burst.is_finite() || burst < 1.0 {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_SIM_CONFIG",
                message: "burst_multiplier must be a finite number >= 1.0".to_string(),
            });
        }
    }
    let routing_mode = parse_simulation_routing_mode(input.routing_mode.as_deref())?;
    let page_id = input
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Ok(SimulationConfig {
        page_id,
        seed: input.seed.unwrap_or(42),
        initial_requests: input.initial_requests.unwrap_or(200).clamp(1, 50_000),
        max_events: input.max_events.unwrap_or(50_000).clamp(1, 500_000),
        mode: SimulationMode::Pure,
        target_rps: input.target_rps,
        burst_multiplier: input.burst_multiplier,
        include_control_flow: input.include_control_flow,
        routing_mode,
        node_overrides: input.node_overrides,
    })
}

/// Provenance bound to every simulation run (`AGENTS.md` §16.0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulationProvenance {
    pub engine_version: String,
    pub document_id: String,
    pub document_revision: u64,
    pub topology_fingerprint: String,
    pub catalog_content_hash: String,
    pub seed: u64,
}

/// Complete output of the `SimulateArchitecture` application use case.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimulationOutcome {
    pub provenance: SimulationProvenance,
    pub validation: ValidationReport,
    pub run: SimulationRun,
}

/// Application service orchestrating validated, bounded discrete-event simulations.
#[derive(Debug, Clone)]
pub struct SimulationService {
    catalog: Arc<CatalogService>,
}

impl SimulationService {
    pub fn new(catalog: Arc<CatalogService>) -> Self {
        Self { catalog }
    }

    /// Validates `doc` against the live catalog (blocking on errors), runs bounded simulation
    /// with cooperative `CancellationCheck`, and attaches deterministic artifact provenance.
    pub fn simulate_architecture(
        &self,
        doc: &ArchitectureDocument,
        config: &SimulationConfig,
        validator_options: ValidatorOptions,
        cancel: &dyn CancellationCheck,
    ) -> Result<SimulationOutcome, ApplicationError> {
        let snap = self.catalog.snapshot();
        let validation = ArchitectureValidator::new(&snap).validate(doc, validator_options);
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        let topo_fp = fingerprint_topology(doc)?;
        let run = simulate_architecture_with_catalog(doc, config, &snap, cancel)?;

        Ok(SimulationOutcome {
            provenance: SimulationProvenance {
                engine_version: SIMULATION_ENGINE_VERSION.to_string(),
                document_id: doc.meta.id.clone(),
                document_revision: doc.document_revision,
                topology_fingerprint: topo_fp,
                catalog_content_hash: snap.catalog().content_hash.clone(),
                seed: config.seed,
            },
            validation,
            run,
        })
    }
}
