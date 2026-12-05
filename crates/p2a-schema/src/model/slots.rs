use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Optional IaC override slot for a container.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerIacSlot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_name: Option<String>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom_args: BTreeMap<String, Value>,
}

/// Optional IaC override slot for a node (Terraform/CDK/Pulumi projection).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeIacSlot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_name: Option<String>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom_args: BTreeMap<String, Value>,
}

/// Optional pricing input configuration (runtime cost results live outside document).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodePricingSlot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sku: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<f64>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub usage_profile: BTreeMap<String, Value>,
}

/// Optional simulation input profile for a node (ephemeral metrics are never stored here).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeSimProfile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_rate_pct: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concurrency_limit: Option<u32>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_hit_rate_pct: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_max_depth: Option<u32>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cold_start_enabled: Option<bool>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests_per_second: Option<f64>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub endpoints: Vec<SimEndpoint>,
}

/// Endpoint routing definition for gateway/API simulation profiles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SimEndpoint {
    pub id: String,
    pub method: String,
    pub path: String,
    pub status: u16,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_node_id: Option<String>,
}
