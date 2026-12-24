//! P1 & P2: Scene construction, collapsed descendant hiding, and 2-rect footprint measurement.

mod annotations;
mod builder;
mod header_layout;
pub mod overrides;

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::LabelPosition;
use p2a_schema::{AnnotationKind, FlowDirection};

use crate::error::LayoutError;
use crate::geometry::{snap_up_to_grid, IntRect, IntSize};
use crate::metrics::LayoutMetrics;
use crate::scene::overrides::{
    ParsedAnnotationOverride, ParsedContainerOverride, ParsedEdgeOverride, ParsedNodeOverride,
};

pub use self::builder::build_scene;

#[derive(Debug, Clone)]
pub struct SceneContainer {
    pub id: String,
    pub label: String,
    pub parent: Option<String>,
    pub depth: u16,
    pub has_icon: bool,
    pub header_h: i32,
    pub header_min_w: i32,
    pub title_w: i32,
    pub collapsed: bool,
    pub ov: ParsedContainerOverride,
}

#[derive(Debug, Clone)]
pub struct SceneNode {
    pub id: String,
    pub parent: Option<String>,
    pub body_size: IntSize,
    pub label_size: IntSize,
    pub label_lines: Vec<String>,
    pub subtitle_lines: Vec<String>,
    pub label_position: LabelPosition,
    /// Total footprint size covering body + gap + label (in local coordinates).
    pub footprint_size: IntSize,
    /// Offset of `body_rect` top-left inside the local footprint box `(0, 0, footprint_size)`.
    pub body_offset_x: i32,
    pub body_offset_y: i32,
    /// Offset of `label_rect` top-left inside the local footprint box.
    pub label_offset_x: i32,
    pub label_offset_y: i32,
    pub ov: ParsedNodeOverride,
}

#[derive(Debug, Clone)]
pub struct SceneEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub effective_from: String,
    pub effective_to: String,
    pub label: Option<String>,
    pub label_lines: Vec<String>,
    pub label_size: IntSize,
    pub label_truncated: bool,
    pub ov: ParsedEdgeOverride,
}

#[derive(Debug, Clone)]
pub struct SceneAnnotation {
    pub id: String,
    pub kind: AnnotationKind,
    pub parent: Option<String>,
    pub attach_to: Option<String>,
    pub lines: Vec<String>,
    pub size: IntSize,
    pub ov: ParsedAnnotationOverride,
}

#[derive(Debug, Clone)]
pub struct Scene {
    pub page_id: String,
    pub direction: FlowDirection,
    pub grid: i32,
    pub metrics: LayoutMetrics,
    pub containers: BTreeMap<String, SceneContainer>,
    pub nodes: BTreeMap<String, SceneNode>,
    pub edges: BTreeMap<String, SceneEdge>,
    pub annotations: BTreeMap<String, SceneAnnotation>,
    pub hidden_ids: BTreeSet<String>,
}

/// Computes `label_rect` relative to a placed `body_rect` for a node.
pub fn place_label_relative_to_body(node: &SceneNode, body_rect: IntRect) -> IntRect {
    if node.label_size.w == 0 || node.label_size.h == 0 {
        return IntRect::ZERO;
    }
    let dx = node.label_offset_x - node.body_offset_x;
    let dy = node.label_offset_y - node.body_offset_y;
    IntRect::new(
        body_rect.x.saturating_add(dx),
        body_rect.y.saturating_add(dy),
        node.label_size.w,
        node.label_size.h,
    )
}

pub(super) fn highest_collapsed_ancestor(
    start: Option<&str>,
    collapsed: &BTreeSet<String>,
    parent_map: &BTreeMap<String, Option<String>>,
    max_depth: usize,
) -> Option<String> {
    let mut highest: Option<String> = None;
    let mut cur: Option<String> = start.map(str::to_string);
    let mut guard = 0usize;
    while let Some(cid) = cur {
        if collapsed.contains(&cid) {
            highest = Some(cid.clone());
        }
        cur = parent_map.get(&cid).cloned().flatten();
        guard += 1;
        if guard > max_depth + 2 {
            break;
        }
    }
    highest
}

pub(super) fn compute_container_depth(
    id: &str,
    parent_map: &BTreeMap<String, Option<String>>,
    max_depth: usize,
) -> Result<u16, LayoutError> {
    let mut depth = 0usize;
    let mut cur = parent_map.get(id).and_then(|p| p.as_deref());
    while let Some(pid) = cur {
        depth += 1;
        if depth > max_depth {
            return Err(LayoutError::LimitExceeded {
                limit: "max_nesting_depth",
                actual: depth,
                max: max_depth,
            });
        }
        cur = parent_map.get(pid).and_then(|p| p.as_deref());
    }
    u16::try_from(depth).map_err(|_| LayoutError::LimitExceeded {
        limit: "max_nesting_depth",
        actual: depth,
        max: max_depth,
    })
}

pub(super) fn compute_node_footprint(
    body: IntSize,
    raw_label: IntSize,
    label_position: LabelPosition,
    metrics: &LayoutMetrics,
    grid: i32,
) -> (IntSize, IntSize, i32, i32, i32, i32) {
    if metrics.card_mode {
        // Card mode embeds label inside `body_rect`; no external label obstacle.
        let card_w = body
            .w
            .max(snap_up_to_grid(raw_label.w + 48, grid))
            .max(metrics.card_min_w);
        let card_h = body
            .h
            .max(snap_up_to_grid(raw_label.h + 16, grid))
            .max(metrics.card_min_h);
        let card_size = IntSize::new(card_w, card_h);
        return (IntSize::ZERO, card_size, 0, 0, 40, 8);
    }

    if raw_label.w == 0 || raw_label.h == 0 {
        return (IntSize::ZERO, body, 0, 0, 0, 0);
    }

    let label = IntSize::new(
        snap_up_to_grid(raw_label.w + 4, grid),
        snap_up_to_grid(raw_label.h, grid),
    );
    let gap = metrics.label_gap;

    match label_position {
        LabelPosition::Bottom => {
            let total_w = body.w.max(label.w);
            let total_h = body.h + gap + label.h;
            let body_ox = (total_w - body.w) / 2;
            let label_ox = (total_w - label.w) / 2;
            (
                label,
                IntSize::new(total_w, total_h),
                body_ox,
                0,
                label_ox,
                body.h + gap,
            )
        }
        LabelPosition::Top => {
            let total_w = body.w.max(label.w);
            let total_h = label.h + gap + body.h;
            let body_ox = (total_w - body.w) / 2;
            let label_ox = (total_w - label.w) / 2;
            (
                label,
                IntSize::new(total_w, total_h),
                body_ox,
                label.h + gap,
                label_ox,
                0,
            )
        }
        LabelPosition::Right => {
            let total_w = body.w + gap + label.w;
            let total_h = body.h.max(label.h);
            let body_oy = (total_h - body.h) / 2;
            let label_oy = (total_h - label.h) / 2;
            (
                label,
                IntSize::new(total_w, total_h),
                0,
                body_oy,
                body.w + gap,
                label_oy,
            )
        }
        LabelPosition::Left => {
            let total_w = label.w + gap + body.w;
            let total_h = body.h.max(label.h);
            let body_oy = (total_h - body.h) / 2;
            let label_oy = (total_h - label.h) / 2;
            (
                label,
                IntSize::new(total_w, total_h),
                label.w + gap,
                body_oy,
                0,
                label_oy,
            )
        }
    }
}
