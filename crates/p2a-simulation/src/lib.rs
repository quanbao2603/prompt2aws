//! Pure deterministic, bounded discrete-event simulation engine (`p2a-simulation`, `AGENTS.md` §12).
//!
//! Architectural invariants:
//! - 100% offline pure core (no clocks, OS threads, network, or non-seeded RNG).
//! - Deterministic across all platforms for the same `(document, seed, config)`.
//! - Hard resource ceilings: `max_events <= 500_000`, `max_hop_depth = 32` (cycle-safe!),
//!   `max_trace_samples = 100`, cooperative `CancellationCheck`.
//! - Produces out-of-document `p2a_schema::profiles::SimulationRun` (never mutates `.p2a.yaml`).

mod engine;
mod error;
mod metrics;
mod node_capacity;
mod profiles;
mod routing;
mod runner_support;

use std::collections::BTreeMap;

use p2a_schema::model::NodeSimProfile;
use p2a_schema::profiles::SimulationMode;
use serde::{Deserialize, Serialize};

pub use engine::{
    simulate_architecture, simulate_architecture_with_catalog, simulate_architecture_with_registry,
};
pub use error::{simulation_error_codes, SimulationError};
pub use metrics::NodeSimulationStats;
pub use p2a_catalog::SimulationProfileDefaults;
pub use profiles::SimulationProfileRegistry;

pub const SIMULATION_ENGINE_VERSION: &str = "p2a-simulation/2";
pub const DEFAULT_MAX_EVENTS: u64 = 50_000;
pub const HARD_MAX_EVENTS: u64 = 500_000;
pub const MAX_HOP_DEPTH: u16 = 32;
pub const MAX_TRACE_SAMPLES: usize = 100;

/// How a node with multiple outgoing data-flow edges routes a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingMode {
    #[default]
    FanOut,
    SinglePath,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimulationConfig {
    pub page_id: Option<String>,
    pub seed: u64,
    pub initial_requests: u32,
    pub max_events: u64,
    pub mode: SimulationMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_rps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burst_multiplier: Option<f64>,
    #[serde(default)]
    pub include_control_flow: bool,
    #[serde(default)]
    pub routing_mode: RoutingMode,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_overrides: BTreeMap<String, NodeSimProfile>,
}

impl Default for SimulationConfig {
    fn default() -> Self {
        Self {
            page_id: None,
            seed: 42,
            initial_requests: 200,
            max_events: DEFAULT_MAX_EVENTS,
            mode: SimulationMode::Pure,
            target_rps: None,
            burst_multiplier: None,
            include_control_flow: false,
            routing_mode: RoutingMode::FanOut,
            node_overrides: BTreeMap::new(),
        }
    }
}
