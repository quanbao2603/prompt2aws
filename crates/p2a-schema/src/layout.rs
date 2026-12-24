use std::collections::BTreeMap;

use schemars::JsonSchema;

use crate::primitives::FlowDirection;
use serde::{Deserialize, Serialize};

/// Manual geometry, layers, and visual overrides persisted separately from `topology`.
/// AI topology patches and auto-layout must never silently overwrite this layer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayoutOverrides {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Layer>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub containers: BTreeMap<String, ContainerLayoutOverride>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub nodes: BTreeMap<String, NodeLayoutOverride>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub edges: BTreeMap<String, EdgeLayoutOverride>,

    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub annotations: BTreeMap<String, AnnotationLayoutOverride>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<LayoutTheme>,
}

impl LayoutOverrides {
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
            && self.containers.is_empty()
            && self.nodes.is_empty()
            && self.edges.is_empty()
            && self.annotations.is_empty()
            && self.theme.is_none()
    }
}

/// Visual layer for visibility/locking toggles on canvas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Layer {
    pub id: String,
    pub name: String,

    #[serde(default = "default_true")]
    pub visible: bool,

    #[serde(default)]
    pub locked: bool,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

fn default_true() -> bool {
    true
}

/// Manual geometry and lock overrides for a container.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerLayoutOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,

    #[serde(default)]
    pub pinned: bool,

    #[serde(default)]
    pub locked: bool,

    #[serde(default)]
    pub collapsed: bool,

    /// Optional local flow direction. Parsed in schema 1.2; layout 2B may defer using it until 2F.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<FlowDirection>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LabelPosition {
    Bottom,
    Right,
    Top,
    Left,
}

/// Manual geometry and label-placement overrides for a node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeLayoutOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,

    #[serde(default)]
    pub pinned: bool,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_position: Option<LabelPosition>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_id: Option<String>,
}

/// Manual geometry override for an annotation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AnnotationLayoutOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,

    #[serde(default)]
    pub pinned: bool,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PortSide {
    Top,
    Right,
    Bottom,
    Left,
}

/// Anchor point along one side of a node/container boundary (`offset` in `[0.0, 1.0]`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PortAnchor {
    pub side: PortSide,
    pub offset: f64,
}

/// 2D coordinate point in diagram space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Point2D {
    pub x: f64,
    pub y: f64,
}

/// Manual routing, port attachment, and color overrides for an edge.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EdgeLayoutOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_port: Option<PortAnchor>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_port: Option<PortAnchor>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waypoints: Vec<Point2D>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_offset: Option<Point2D>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_style: Option<EdgeRoutingStyle>,
}

impl EdgeLayoutOverride {
    pub fn is_empty(&self) -> bool {
        self.source_port.is_none()
            && self.target_port.is_none()
            && self.waypoints.is_empty()
            && self.label_offset.is_none()
            && self.color.is_none()
            && self.routing_style.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreset {
    AwsOfficial,
    MinimalBw,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EdgeRoutingStyle {
    Orthogonal,
    SmoothStep,
    Bezier,
    Straight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeDisplayMode {
    Icon,
    Card,
}

/// Page-wide presentation theme overrides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LayoutTheme {
    pub preset: ThemePreset,
    pub edge_routing: EdgeRoutingStyle,
    pub node_display: NodeDisplayMode,
}
