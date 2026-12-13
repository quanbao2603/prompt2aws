use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ValidationReport;
use crate::layout::{EdgeRoutingStyle, LabelPosition, Layer, LayoutTheme, Point2D, PortAnchor};
use crate::model::{
    Annotation, AnnotationKind, ArchitectureDocument, AwsResourceRef, BorderStyle, CatalogRef,
    Container, ContainerIacSlot, ContainerKind, Edge, EdgeDirection, EdgeRelation,
    EdgeSemanticStyle, EdgeSimAction, IconRef, Node, NodeIacSlot, NodeKind, NodePricingSlot,
    NodeSimProfile,
};

pub const CURRENT_PATCH_VERSION: u32 = 1;

/// Origin actor for auditability (AGENTS.md §10 distinguishes `mcp-agent:<client>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PatchActor {
    User,
    Ai,
    Canvas,
    Cli,
    McpAgent(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PatchSource {
    pub actor: PatchActor,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,

    pub request_id: String,
}

fn default_topology_patch_kind() -> String {
    "topology".to_string()
}

fn default_layout_patch_kind() -> String {
    "layout".to_string()
}

fn default_patch_version() -> u32 {
    CURRENT_PATCH_VERSION
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Semantic-only atomic patch. Cannot express coordinates, waypoints, ports, or raw XML.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TopologyPatch {
    #[serde(default = "default_topology_patch_kind")]
    pub patch_kind: String,

    #[serde(default = "default_patch_version")]
    pub patch_version: u32,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_revision: Option<u64>,

    pub target_page_id: String,
    pub base_topology_fingerprint: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_full_fingerprint: Option<String>,

    pub summary: String,
    pub source: PatchSource,
    pub operations: Vec<TopologyOperation>,
}

/// Semantic topology operations (no geometry/layout fields permitted).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum TopologyOperation {
    AddContainer {
        container: Container,
    },
    UpdateContainer {
        id: String,
        changes: ContainerChanges,
    },
    DeleteContainer {
        id: String,
        #[serde(default)]
        cascade: bool,
    },
    AddNode {
        node: Node,
    },
    UpdateNode {
        id: String,
        changes: NodeChanges,
    },
    DeleteNode {
        id: String,
        #[serde(default)]
        cascade: bool,
    },
    MoveNodeParent {
        id: String,
        parent: Option<String>,
    },
    AddEdge {
        edge: Edge,
    },
    UpdateEdge {
        id: String,
        changes: EdgeChanges,
    },
    DeleteEdge {
        id: String,
    },
    AddAnnotation {
        annotation: Annotation,
    },
    UpdateAnnotation {
        id: String,
        changes: AnnotationChanges,
    },
    DeleteAnnotation {
        id: String,
    },
}

fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContainerChanges {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ContainerKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub subtitle: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon_ref: Option<Option<IconRef>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub border_style: Option<Option<BorderStyle>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, Value>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub iac: Option<Option<ContainerIacSlot>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub aws_ref: Option<Option<AwsResourceRef>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeChanges {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<NodeKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub subtitle: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub catalog_ref: Option<Option<CatalogRef>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon_ref: Option<Option<IconRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, Value>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub iac: Option<Option<NodeIacSlot>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub pricing: Option<Option<NodePricingSlot>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub simulation: Option<Option<NodeSimProfile>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub aws_ref: Option<Option<AwsResourceRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_data: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EdgeChanges {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub label: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<EdgeDirection>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub relation: Option<Option<EdgeRelation>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub style: Option<Option<EdgeSemanticStyle>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub iac_dependency: Option<Option<bool>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub simulation_action: Option<Option<EdgeSimAction>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnnotationChanges {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<AnnotationKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub attach_to: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent: Option<Option<String>>,
}

/// Geometry-only atomic patch emitted by canvas drag/resize or explicit layout commands.
/// Cannot mutate semantic topology fields (`service`, `kind`, `parent`, `relation`, etc.).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutPatch {
    #[serde(default = "default_layout_patch_kind")]
    pub patch_kind: String,

    #[serde(default = "default_patch_version")]
    pub patch_version: u32,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_revision: Option<u64>,

    pub target_page_id: String,
    pub base_full_fingerprint: String,
    pub source: PatchSource,
    pub operations: Vec<LayoutOperation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Size2D {
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum LayoutOperation {
    PinContainer {
        id: String,
        position: Point2D,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size2D>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locked: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        collapsed: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer_id: Option<String>,
    },
    UnpinContainer {
        id: String,
    },
    PinNode {
        id: String,
        position: Point2D,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size2D>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label_position: Option<LabelPosition>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer_id: Option<String>,
    },
    UnpinNode {
        id: String,
    },
    SetEdgeRoute {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_port: Option<PortAnchor>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_port: Option<PortAnchor>,
        #[serde(default)]
        waypoints: Vec<Point2D>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label_offset: Option<Point2D>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        routing_style: Option<EdgeRoutingStyle>,
        #[serde(default, skip_serializing_if = "is_false")]
        clear_routing_style: bool,
    },
    PinAnnotation {
        id: String,
        position: Point2D,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size2D>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer_id: Option<String>,
    },
    SetTheme {
        theme: LayoutTheme,
    },
    UpsertLayer {
        layer: Layer,
    },
    DeleteLayer {
        id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    TopologyStale,
    FullDocumentStale,
    RequiresApproval,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PatchConflict {
    pub kind: ConflictKind,
    pub code: String,
    pub message: String,
    pub expected_fingerprint: Option<String>,
    pub current_fingerprint: Option<String>,
    pub affected_ids: Vec<String>,
}

/// Outcome of an atomic patch attempt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PatchApplyOutcome {
    Applied {
        document: Box<ArchitectureDocument>,
        validation: ValidationReport,
        topology_fingerprint: String,
        full_fingerprint: String,
    },
    Conflict {
        conflict: PatchConflict,
    },
}
