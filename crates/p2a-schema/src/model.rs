use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::layout::LayoutOverrides;
use crate::profiles::DocumentProfiles;
use crate::projection::PageProjections;
use crate::{CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION};

pub fn default_schema_version() -> u32 {
    CURRENT_SCHEMA_VERSION
}

pub fn default_spec_revision() -> String {
    CURRENT_SPEC_REVISION.to_string()
}

pub fn default_flow_direction() -> FlowDirection {
    FlowDirection::Lr
}

pub fn default_node_kind() -> NodeKind {
    NodeKind::Service
}

pub fn default_edge_direction() -> EdgeDirection {
    EdgeDirection::OneWay
}

/// Canonical root architecture document (`.p2a.yaml` / `.p2a.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArchitectureDocument {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,

    #[serde(default = "default_spec_revision")]
    pub spec_revision: String,

    #[serde(default)]
    pub document_revision: u64,

    pub meta: DocumentMeta,

    pub pages: Vec<ArchitecturePage>,

    #[serde(default, skip_serializing_if = "DocumentProfiles::is_empty")]
    pub profiles: DocumentProfiles,

    /// Namespaced extensions (`x-<owner>`). Preserved on round-trip.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Value>,
}

/// Project-level identity, provenance, and non-secret defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentMeta {
    pub id: String,
    pub title: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_region: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws_account_alias: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_ref: Option<CatalogSnapshotRef>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

/// Snapshot provenance of the catalog used to resolve icons and rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogSnapshotRef {
    pub catalog_id: String,
    pub schema_version: u32,
    pub content_hash: String,
}

/// Single architecture view/page inside a multi-page document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArchitecturePage {
    pub id: String,
    pub name: String,

    #[serde(default = "default_flow_direction")]
    pub direction: FlowDirection,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,

    pub topology: Topology,

    #[serde(default, skip_serializing_if = "LayoutOverrides::is_empty")]
    pub layout_overrides: LayoutOverrides,

    #[serde(default, skip_serializing_if = "PageProjections::is_empty")]
    pub projections: PageProjections,
}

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

/// Canonical semantic architecture graph (strictly free of layout coordinates).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Topology {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub containers: Vec<Container>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<Node>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<Edge>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<Annotation>,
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

/// Open-set container kind: built-in AWS/logical kinds plus custom namespaced strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainerKind {
    AwsCloud,
    AwsAccount,
    Region,
    Vpc,
    AvailabilityZone,
    PublicSubnet,
    PrivateSubnet,
    SecurityGroup,
    AutoScalingGroup,
    ComponentGroup,
    OnPremises,
    ExternalZone,
    Custom(String),
}

impl ContainerKind {
    pub fn as_str(&self) -> &str {
        match self {
            Self::AwsCloud => "aws_cloud",
            Self::AwsAccount => "aws_account",
            Self::Region => "region",
            Self::Vpc => "vpc",
            Self::AvailabilityZone => "availability_zone",
            Self::PublicSubnet => "public_subnet",
            Self::PrivateSubnet => "private_subnet",
            Self::SecurityGroup => "security_group",
            Self::AutoScalingGroup => "auto_scaling_group",
            Self::ComponentGroup => "component_group",
            Self::OnPremises => "on_premises",
            Self::ExternalZone => "external_zone",
            Self::Custom(s) => s.as_str(),
        }
    }

    pub fn from_wire_str(value: &str) -> Self {
        match value {
            "aws_cloud" => Self::AwsCloud,
            "aws_account" => Self::AwsAccount,
            "region" => Self::Region,
            "vpc" => Self::Vpc,
            "availability_zone" => Self::AvailabilityZone,
            "public_subnet" => Self::PublicSubnet,
            "private_subnet" => Self::PrivateSubnet,
            "security_group" => Self::SecurityGroup,
            "auto_scaling_group" => Self::AutoScalingGroup,
            "component_group" => Self::ComponentGroup,
            "on_premises" => Self::OnPremises,
            "external_zone" => Self::ExternalZone,
            other => Self::Custom(other.to_string()),
        }
    }

    /// Default AWS scope implied by this container kind, if any.
    /// `ComponentGroup` and `Custom` inherit scope from their parent container.
    pub fn default_aws_scope(&self) -> Option<AwsScope> {
        match self {
            Self::AwsCloud | Self::AwsAccount => Some(AwsScope::Global),
            Self::Region => Some(AwsScope::Regional),
            Self::Vpc => Some(AwsScope::Vpc),
            Self::AvailabilityZone => Some(AwsScope::Az),
            Self::PublicSubnet
            | Self::PrivateSubnet
            | Self::SecurityGroup
            | Self::AutoScalingGroup => Some(AwsScope::Subnet),
            Self::OnPremises | Self::ExternalZone => Some(AwsScope::External),
            Self::ComponentGroup | Self::Custom(_) => None,
        }
    }
}

impl Serialize for ContainerKind {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ContainerKind {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::from_wire_str(&raw))
    }
}

impl JsonSchema for ContainerKind {
    fn schema_name() -> String {
        "ContainerKind".to_string()
    }

    fn json_schema(generator: &mut schemars::gen::SchemaGenerator) -> schemars::schema::Schema {
        String::json_schema(generator)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BorderStyle {
    Solid,
    Dashed,
}

/// Hierarchical semantic boundary or logical component group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Container {
    pub id: String,
    pub kind: ContainerKind,
    pub label: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_ref: Option<IconRef>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_style: Option<BorderStyle>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, Value>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iac: Option<ContainerIacSlot>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws_ref: Option<AwsResourceRef>,
}

/// Open-set semantic node kind supporting both AWS services and provider-neutral nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKind {
    Service,
    Resource,
    Actor,
    TrafficSource,
    System,
    Database,
    Queue,
    ExternalSystem,
    Custom(String),
}

impl NodeKind {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Service => "service",
            Self::Resource => "resource",
            Self::Actor => "actor",
            Self::TrafficSource => "traffic_source",
            Self::System => "system",
            Self::Database => "database",
            Self::Queue => "queue",
            Self::ExternalSystem => "external_system",
            Self::Custom(s) => s.as_str(),
        }
    }

    pub fn from_wire_str(value: &str) -> Self {
        match value {
            "service" => Self::Service,
            "resource" => Self::Resource,
            "actor" => Self::Actor,
            "traffic_source" => Self::TrafficSource,
            "system" => Self::System,
            "database" => Self::Database,
            "queue" => Self::Queue,
            "external_system" => Self::ExternalSystem,
            other => Self::Custom(other.to_string()),
        }
    }
}

impl Serialize for NodeKind {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for NodeKind {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::from_wire_str(&raw))
    }
}

impl JsonSchema for NodeKind {
    fn schema_name() -> String {
        "NodeKind".to_string()
    }

    fn json_schema(generator: &mut schemars::gen::SchemaGenerator) -> schemars::schema::Schema {
        String::json_schema(generator)
    }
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

/// Architecture component, cloud service, resource, actor, or external system.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Node {
    pub id: String,

    #[serde(default = "default_node_kind")]
    pub kind: NodeKind,

    pub label: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_ref: Option<CatalogRef>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_ref: Option<IconRef>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, Value>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iac: Option<NodeIacSlot>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing: Option<NodePricingSlot>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simulation: Option<NodeSimProfile>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws_ref: Option<AwsResourceRef>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom_data: BTreeMap<String, Value>,
}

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

/// Edge arrow direction semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EdgeDirection {
    OneWay,
    Bidirectional,
    None,
}

/// Semantic relationship carried by an edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EdgeRelation {
    Traffic,
    DataRead,
    DataWrite,
    EventTrigger,
    Deploy,
    Monitoring,
    Auth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EdgeEmphasis {
    Normal,
    Primary,
    Muted,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EdgeSemanticStyle {
    #[serde(default)]
    pub dashed: bool,

    #[serde(default)]
    pub animated: bool,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emphasis: Option<EdgeEmphasis>,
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

/// Semantic connection between two nodes or containers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Edge {
    pub id: String,
    pub from: String,
    pub to: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,

    #[serde(default = "default_edge_direction")]
    pub direction: EdgeDirection,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relation: Option<EdgeRelation>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<EdgeSemanticStyle>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iac_dependency: Option<bool>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simulation_action: Option<EdgeSimAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Note,
    Callout,
    Legend,
}

/// Presentation-only semantic annotation excluded from cloud resource validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Annotation {
    pub id: String,
    pub kind: AnnotationKind,
    pub text: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attach_to: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}
