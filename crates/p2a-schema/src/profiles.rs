use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::primitives::{EdgeSimAction, NodeSimProfile};

/// Optional document-level semantic profiles (input configuration only, never runtime artifacts).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentProfiles {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws: Option<AwsProfileConfig>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iac: Option<IacProfileConfig>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing: Option<PricingProfileConfig>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simulation: Option<SimulationProfileConfig>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ministack: Option<MiniStackProfileConfig>,
}

impl DocumentProfiles {
    pub fn is_empty(&self) -> bool {
        self.aws.is_none()
            && self.iac.is_none()
            && self.pricing.is_none()
            && self.simulation.is_none()
            && self.ministack.is_none()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AwsProfileConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_region: Option<String>,

    #[serde(default)]
    pub strict_scope_validation: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IacProfileConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_version: Option<String>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PricingProfileConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_region: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SimulationMode {
    Pure,
    MinistackHybrid,
}

/// Persisted simulation input profile (runtime runs, traces, and metrics live in `SimulationRun`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SimulationProfileConfig {
    pub profile_id: String,
    pub mode: SimulationMode,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_events: Option<u64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_profiles: BTreeMap<String, NodeSimProfile>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub edge_actions: BTreeMap<String, EdgeSimAction>,
}

/// Strictly non-secret MiniStack configuration (credentials are never stored in document files).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MiniStackProfileConfig {
    pub endpoint: String,
    pub region: String,

    #[serde(default)]
    pub enabled: bool,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability_mode: Option<String>,
}

/// Execution status of an out-of-document simulation run artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SimulationRunStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

/// Out-of-document runtime simulation artifact stored in SQLite/run store (never in `.p2a.yaml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SimulationRun {
    pub run_id: String,
    pub document_id: String,
    pub document_revision: u64,
    pub mode: SimulationMode,
    pub status: SimulationRunStatus,
    pub started_at: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metrics: BTreeMap<String, Value>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traces: Vec<Value>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}
