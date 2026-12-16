//! Bounded deterministic architecture simulation use-case service (`P0-6`, `P1-3`).
//!
//! Validates the document against the live `CatalogService` snapshot before invoking
//! `p2a_simulation::simulate_architecture_with_catalog` with cooperative cancellation and full provenance.
//! Pure core (zero OS, network, or runtime dependencies).

use std::sync::Arc;

use p2a_ports::CancellationCheck;
use p2a_schema::profiles::SimulationRun;
use p2a_schema::{fingerprint_topology, ArchitectureDocument, ValidationReport};
use p2a_simulation::{
    simulate_architecture_with_catalog, SimulationConfig, SIMULATION_ENGINE_VERSION,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use crate::catalog_service::CatalogService;
use crate::ApplicationError;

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
