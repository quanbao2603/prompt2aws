//! Pure deterministic, bounded discrete-event simulation engine (`p2a-simulation`, `AGENTS.md` §12).
//!
//! Architectural invariants:
//! - 100% offline & `wasm32-unknown-unknown` clean (no clocks, OS threads, or non-seeded RNG).
//! - Deterministic across native and WASM for the same `(document, seed, config)`.
//! - Hard resource ceilings: `max_events <= 500_000`, `max_hop_depth = 32` (cycle-safe!),
//!   `max_trace_samples = 100`, cooperative `CancellationCheck`.
//! - Produces out-of-document `p2a_schema::profiles::SimulationRun` (never mutates `.p2a.yaml`).

mod engine;
mod error;
mod metrics;

use p2a_schema::profiles::SimulationMode;
use serde::{Deserialize, Serialize};

pub use engine::simulate_architecture;
pub use error::{simulation_error_codes, SimulationError};

pub const SIMULATION_ENGINE_VERSION: &str = "p2a-simulation/1";
pub const DEFAULT_MAX_EVENTS: u64 = 50_000;
pub const HARD_MAX_EVENTS: u64 = 500_000;
pub const MAX_HOP_DEPTH: u16 = 32;
pub const MAX_TRACE_SAMPLES: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulationConfig {
    pub page_id: Option<String>,
    pub seed: u64,
    pub initial_requests: u32,
    pub max_events: u64,
    pub mode: SimulationMode,
}

impl Default for SimulationConfig {
    fn default() -> Self {
        Self {
            page_id: None,
            seed: 42,
            initial_requests: 200,
            max_events: DEFAULT_MAX_EVENTS,
            mode: SimulationMode::Pure,
        }
    }
}
