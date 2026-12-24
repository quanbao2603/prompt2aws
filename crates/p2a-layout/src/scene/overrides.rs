//! ONLY module in `p2a-layout` allowed to touch `f64` from `p2a_schema::LayoutOverrides` (invariant L4).
//!
//! All coordinates, sizes, port offsets, and waypoints are deterministically quantized to `i32`
//! (or `u16` permille `0..=1000`) via IEEE 754 `round_ties_even()` with explicit range guards.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::{
    AnnotationLayoutOverride, ContainerLayoutOverride, EdgeLayoutOverride, EdgeRoutingStyle,
    LabelPosition, LayoutOverrides, NodeDisplayMode, NodeLayoutOverride, PortAnchor, PortSide,
};
use p2a_schema::{FlowDirection, Topology, ValidationIssue};

use crate::codes;
use crate::geometry::IntPoint;
use crate::limits::LayoutLimits;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPortAnchor {
    pub side: PortSide,
    pub offset_permille: u16,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedContainerOverride {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub min_w: Option<i32>,
    pub min_h: Option<i32>,
    pub pinned: bool,
    pub collapsed: bool,
    /// Parsed & preserved from schema revision 1.2 (D10); layout 2B uses page direction.
    pub direction: Option<FlowDirection>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedNodeOverride {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub w: Option<i32>,
    pub h: Option<i32>,
    pub pinned: bool,
    pub label_position: Option<LabelPosition>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedEdgeOverride {
    pub source_port: Option<ParsedPortAnchor>,
    pub target_port: Option<ParsedPortAnchor>,
    pub waypoints: Vec<IntPoint>,
    pub label_offset: Option<IntPoint>,
    pub color: Option<String>,
    pub routing_style: Option<EdgeRoutingStyle>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedAnnotationOverride {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub w: Option<i32>,
    pub h: Option<i32>,
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedOverrides {
    pub containers: BTreeMap<String, ParsedContainerOverride>,
    pub nodes: BTreeMap<String, ParsedNodeOverride>,
    pub edges: BTreeMap<String, ParsedEdgeOverride>,
    pub annotations: BTreeMap<String, ParsedAnnotationOverride>,
    pub node_display: NodeDisplayMode,
    pub edge_routing: EdgeRoutingStyle,
}

/// Deterministic IEEE 754 round-to-nearest-ties-to-even quantization `f64 -> i32`.
pub fn quantize_f64_to_i32(value: f64, coord_bound: i32) -> Option<i32> {
    if !value.is_finite() {
        return None;
    }
    let bound_f = f64::from(coord_bound);
    if value.abs() > bound_f {
        return None;
    }
    let rounded = value.round_ties_even();
    if rounded.abs() > bound_f {
        return None;
    }
    Some(rounded as i32)
}

/// Deterministic conversion of `PortAnchor.offset` (`[0.0, 1.0]`) into permille `0..=1000`.
pub fn quantize_port_offset_permille(offset: f64) -> Option<u16> {
    if !offset.is_finite() || !(0.0..=1.0).contains(&offset) {
        return None;
    }
    let scaled = (offset * 1000.0).round_ties_even().clamp(0.0, 1000.0);
    Some(scaled as u16)
}

pub fn parse_overrides(
    topology: &Topology,
    raw: &LayoutOverrides,
    limits: &LayoutLimits,
    diagnostics: &mut Vec<ValidationIssue>,
) -> ParsedOverrides {
    let container_ids: BTreeSet<&str> = topology.containers.iter().map(|c| c.id.as_str()).collect();
    let node_ids: BTreeSet<&str> = topology.nodes.iter().map(|n| n.id.as_str()).collect();
    let edge_ids: BTreeSet<&str> = topology.edges.iter().map(|e| e.id.as_str()).collect();
    let annotation_ids: BTreeSet<&str> =
        topology.annotations.iter().map(|a| a.id.as_str()).collect();

    let mut containers = BTreeMap::new();
    for (id, ov) in &raw.containers {
        if !container_ids.contains(id.as_str()) {
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_ORPHAN_OVERRIDE,
                format!("layout_overrides.containers.{id}"),
                format!(
                    "container override '{id}' does not match any container; ignored and preserved"
                ),
            ));
            continue;
        }
        containers.insert(
            id.clone(),
            parse_container_override(id, ov, limits, diagnostics),
        );
    }

    let mut nodes = BTreeMap::new();
    for (id, ov) in &raw.nodes {
        if !node_ids.contains(id.as_str()) {
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_ORPHAN_OVERRIDE,
                format!("layout_overrides.nodes.{id}"),
                format!("node override '{id}' does not match any node; ignored and preserved"),
            ));
            continue;
        }
        nodes.insert(id.clone(), parse_node_override(id, ov, limits, diagnostics));
    }

    let mut edges = BTreeMap::new();
    for (id, ov) in &raw.edges {
        if !edge_ids.contains(id.as_str()) {
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_ORPHAN_OVERRIDE,
                format!("layout_overrides.edges.{id}"),
                format!("edge override '{id}' does not match any edge; ignored and preserved"),
            ));
            continue;
        }
        edges.insert(id.clone(), parse_edge_override(id, ov, limits, diagnostics));
    }

    let mut annotations = BTreeMap::new();
    for (id, ov) in &raw.annotations {
        if !annotation_ids.contains(id.as_str()) {
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_ORPHAN_OVERRIDE,
                format!("layout_overrides.annotations.{id}"),
                format!(
                    "annotation override '{id}' does not match any annotation; ignored and preserved"
                ),
            ));
            continue;
        }
        annotations.insert(
            id.clone(),
            parse_annotation_override(id, ov, limits, diagnostics),
        );
    }

    let (node_display, edge_routing) = match &raw.theme {
        Some(theme) => (theme.node_display, theme.edge_routing),
        None => (NodeDisplayMode::Icon, EdgeRoutingStyle::Orthogonal),
    };

    ParsedOverrides {
        containers,
        nodes,
        edges,
        annotations,
        node_display,
        edge_routing,
    }
}

fn parse_coord(
    val: Option<f64>,
    path: &str,
    limits: &LayoutLimits,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Option<i32> {
    let raw = val?;
    match quantize_f64_to_i32(raw, limits.coord_bound) {
        Some(q) => Some(q),
        None => {
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_PIN_OUT_OF_RANGE,
                path,
                format!(
                    "coordinate exceeds ±{} bound and was ignored",
                    limits.coord_bound
                ),
            ));
            None
        }
    }
}

fn parse_positive_dim(
    val: Option<f64>,
    path: &str,
    limits: &LayoutLimits,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Option<i32> {
    let q = parse_coord(val, path, limits, diagnostics)?;
    if q <= 0 {
        diagnostics.push(ValidationIssue::warning(
            codes::LAYOUT_PIN_OUT_OF_RANGE,
            path,
            "quantized dimension must be >= 1; ignored",
        ));
        None
    } else {
        Some(q)
    }
}

fn parse_container_override(
    id: &str,
    ov: &ContainerLayoutOverride,
    limits: &LayoutLimits,
    diagnostics: &mut Vec<ValidationIssue>,
) -> ParsedContainerOverride {
    let x = parse_coord(
        ov.x,
        &format!("layout_overrides.containers.{id}.x"),
        limits,
        diagnostics,
    );
    let y = parse_coord(
        ov.y,
        &format!("layout_overrides.containers.{id}.y"),
        limits,
        diagnostics,
    );
    let min_w = parse_positive_dim(
        ov.w,
        &format!("layout_overrides.containers.{id}.w"),
        limits,
        diagnostics,
    );
    let min_h = parse_positive_dim(
        ov.h,
        &format!("layout_overrides.containers.{id}.h"),
        limits,
        diagnostics,
    );
    let mut pinned = ov.pinned;
    if pinned && (x.is_none() || y.is_none()) {
        diagnostics.push(ValidationIssue::warning(
            codes::LAYOUT_PIN_INCOMPLETE,
            format!("layout_overrides.containers.{id}"),
            format!("pinned container '{id}' is missing x or y; position pin ignored"),
        ));
        pinned = false;
    }
    // `ov.locked` is intentionally ignored by layout (UI-only lock per D3).
    ParsedContainerOverride {
        x,
        y,
        min_w,
        min_h,
        pinned,
        collapsed: ov.collapsed,
        direction: ov.direction,
    }
}

fn parse_node_override(
    id: &str,
    ov: &NodeLayoutOverride,
    limits: &LayoutLimits,
    diagnostics: &mut Vec<ValidationIssue>,
) -> ParsedNodeOverride {
    let x = parse_coord(
        ov.x,
        &format!("layout_overrides.nodes.{id}.x"),
        limits,
        diagnostics,
    );
    let y = parse_coord(
        ov.y,
        &format!("layout_overrides.nodes.{id}.y"),
        limits,
        diagnostics,
    );
    let w = parse_positive_dim(
        ov.w,
        &format!("layout_overrides.nodes.{id}.w"),
        limits,
        diagnostics,
    );
    let h = parse_positive_dim(
        ov.h,
        &format!("layout_overrides.nodes.{id}.h"),
        limits,
        diagnostics,
    );
    let mut pinned = ov.pinned;
    if pinned && (x.is_none() || y.is_none()) {
        diagnostics.push(ValidationIssue::warning(
            codes::LAYOUT_PIN_INCOMPLETE,
            format!("layout_overrides.nodes.{id}"),
            format!("pinned node '{id}' is missing x or y; position pin ignored"),
        ));
        pinned = false;
    }
    ParsedNodeOverride {
        x,
        y,
        w,
        h,
        pinned,
        label_position: ov.label_position,
    }
}

fn parse_port(anchor: Option<PortAnchor>) -> Option<ParsedPortAnchor> {
    let a = anchor?;
    let offset_permille = quantize_port_offset_permille(a.offset)?;
    Some(ParsedPortAnchor {
        side: a.side,
        offset_permille,
    })
}

fn parse_edge_override(
    id: &str,
    ov: &EdgeLayoutOverride,
    limits: &LayoutLimits,
    diagnostics: &mut Vec<ValidationIssue>,
) -> ParsedEdgeOverride {
    let mut waypoints = Vec::with_capacity(ov.waypoints.len());
    let mut valid_waypoints = true;
    for (idx, wp) in ov.waypoints.iter().enumerate() {
        let px = parse_coord(
            Some(wp.x),
            &format!("layout_overrides.edges.{id}.waypoints[{idx}].x"),
            limits,
            diagnostics,
        );
        let py = parse_coord(
            Some(wp.y),
            &format!("layout_overrides.edges.{id}.waypoints[{idx}].y"),
            limits,
            diagnostics,
        );
        match (px, py) {
            (Some(x), Some(y)) => waypoints.push(IntPoint::new(x, y)),
            _ => {
                valid_waypoints = false;
            }
        }
    }
    if !valid_waypoints {
        waypoints.clear();
    }

    let label_offset = ov.label_offset.and_then(|lo| {
        let dx = parse_coord(
            Some(lo.x),
            &format!("layout_overrides.edges.{id}.label_offset.x"),
            limits,
            diagnostics,
        )?;
        let dy = parse_coord(
            Some(lo.y),
            &format!("layout_overrides.edges.{id}.label_offset.y"),
            limits,
            diagnostics,
        )?;
        Some(IntPoint::new(dx, dy))
    });

    ParsedEdgeOverride {
        source_port: parse_port(ov.source_port),
        target_port: parse_port(ov.target_port),
        waypoints,
        label_offset,
        color: ov.color.clone(),
        routing_style: ov.routing_style,
    }
}

fn parse_annotation_override(
    id: &str,
    ov: &AnnotationLayoutOverride,
    limits: &LayoutLimits,
    diagnostics: &mut Vec<ValidationIssue>,
) -> ParsedAnnotationOverride {
    let x = parse_coord(
        ov.x,
        &format!("layout_overrides.annotations.{id}.x"),
        limits,
        diagnostics,
    );
    let y = parse_coord(
        ov.y,
        &format!("layout_overrides.annotations.{id}.y"),
        limits,
        diagnostics,
    );
    let w = parse_positive_dim(
        ov.w,
        &format!("layout_overrides.annotations.{id}.w"),
        limits,
        diagnostics,
    );
    let h = parse_positive_dim(
        ov.h,
        &format!("layout_overrides.annotations.{id}.h"),
        limits,
        diagnostics,
    );
    let mut pinned = ov.pinned;
    if pinned && (x.is_none() || y.is_none()) {
        diagnostics.push(ValidationIssue::warning(
            codes::LAYOUT_PIN_INCOMPLETE,
            format!("layout_overrides.annotations.{id}"),
            format!("pinned annotation '{id}' is missing x or y; position pin ignored"),
        ));
        pinned = false;
    }
    ParsedAnnotationOverride { x, y, w, h, pinned }
}
