//! Shared pure domain primitive types and description byte limits used across schema modules.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Hard UTF-8 byte ceiling per `Edge.description` (`16 KiB`).
pub const MAX_EDGE_DESCRIPTION_BYTES: usize = 16 * 1024;
/// AI generation budget ceiling for `Edge.description` bytes per page (`256 KiB`).
pub const MAX_AI_PAGE_DESCRIPTION_BYTES: usize = 256 * 1024;
/// Hard UTF-8 byte ceiling for total `Edge.description` bytes across a document (`1 MiB`).
pub const MAX_DOCUMENT_DESCRIPTION_BYTES: usize = 1024 * 1024;

/// Primary layout flow direction hint for a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum FlowDirection {
    #[serde(rename = "LR")]
    Lr,
    #[serde(rename = "TB")]
    Tb,
    #[serde(rename = "RL")]
    Rl,
    #[serde(rename = "BT")]
    Bt,
}

/// AWS scope classification used by AWS profile validators and curated rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AwsScope {
    Global,
    Regional,
    Vpc,
    Az,
    Subnet,
    External,
}

/// Kind of entry in an icon/service catalog (aligned with `aws-icons` hierarchy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CatalogEntryKind {
    Category,
    Service,
    Resource,
    Group,
}

/// Stable reference to a catalog entry (separated from lookup aliases).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogRef {
    pub catalog_id: String,
    pub entry_id: String,
    pub kind: CatalogEntryKind,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,

    pub slug: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_entry_id: Option<String>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_content_hash: Option<String>,
}

/// Non-AWS or custom namespaced icon reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IconRef {
    pub namespace: String,
    pub icon_id: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
}

/// Source provenance of a live or emulated AWS resource binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AwsRefSource {
    Manual,
    AwsDiscovery,
    Ministack,
}

/// Non-secret reference to a real AWS or MiniStack resource.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AwsResourceRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arn: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_id: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,

    pub source: AwsRefSource,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EdgeSimActionType {
    Read,
    Write,
    Trigger,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EdgeSimAction {
    pub action_type: EdgeSimActionType,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_template: Option<String>,
}
