//! P1 & P2: Scene construction, collapsed descendant hiding, and 2-rect footprint measurement.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::LabelPosition;
use p2a_schema::{ArchitecturePage, FlowDirection, ValidationIssue};

use crate::codes;
use crate::error::LayoutError;
use crate::geometry::{snap_up_to_grid, IntRect, IntSize};
use crate::limits::LayoutLimits;
use crate::metrics::{container_has_header_icon, LayoutMetrics};
use crate::overrides::{
    ParsedAnnotationOverride, ParsedContainerOverride, ParsedEdgeOverride, ParsedNodeOverride,
    ParsedOverrides,
};
use crate::text::{wrap_text, TextMeasurer};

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
    pub ov: ParsedEdgeOverride,
}

#[derive(Debug, Clone)]
pub struct SceneAnnotation {
    pub id: String,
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

pub fn build_scene(
    page: &ArchitecturePage,
    overrides: &ParsedOverrides,
    metrics: LayoutMetrics,
    grid: i32,
    limits: &LayoutLimits,
    measurer: &dyn TextMeasurer,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Result<Scene, LayoutError> {
    if page.topology.containers.len() > limits.max_containers {
        return Err(LayoutError::LimitExceeded {
            limit: "max_containers",
            actual: page.topology.containers.len(),
            max: limits.max_containers,
        });
    }
    if page.topology.nodes.len() > limits.max_nodes {
        return Err(LayoutError::LimitExceeded {
            limit: "max_nodes",
            actual: page.topology.nodes.len(),
            max: limits.max_nodes,
        });
    }
    if page.topology.edges.len() > limits.max_edges {
        return Err(LayoutError::LimitExceeded {
            limit: "max_edges",
            actual: page.topology.edges.len(),
            max: limits.max_edges,
        });
    }

    // Build parent map for containers to compute depths and collapsed hiding.
    let container_parent_map: BTreeMap<String, Option<String>> = page
        .topology
        .containers
        .iter()
        .map(|c| (c.id.clone(), c.parent.clone()))
        .collect();

    let mut collapsed_containers: BTreeSet<String> = BTreeSet::new();
    for c in &page.topology.containers {
        if overrides
            .containers
            .get(&c.id)
            .is_some_and(|ov| ov.collapsed)
        {
            collapsed_containers.insert(c.id.clone());
        }
    }

    let mut hidden_ids: BTreeSet<String> = BTreeSet::new();
    let mut visible_ancestor_of: BTreeMap<String, String> = BTreeMap::new();

    // Build visible containers and check nesting depth.
    let mut containers: BTreeMap<String, SceneContainer> = BTreeMap::new();
    for c in &page.topology.containers {
        let depth =
            compute_container_depth(&c.id, &container_parent_map, limits.max_nesting_depth)?;
        if let Some(anc) = highest_collapsed_ancestor(
            c.parent.as_deref(),
            &collapsed_containers,
            &container_parent_map,
            limits.max_nesting_depth,
        ) {
            hidden_ids.insert(c.id.clone());
            visible_ancestor_of.insert(c.id.clone(), anc);
            continue;
        }
        let ov = overrides.containers.get(&c.id).cloned().unwrap_or_default();
        let has_icon = container_has_header_icon(c);
        let header_h = metrics.header_height(has_icon);
        let title_w = measurer.measure_line_width(&c.label, metrics.label_font_size);
        let icon_allowance = if has_icon {
            metrics.container_header_icon_size + 8
        } else {
            0
        };
        let header_min_w = snap_up_to_grid(
            (icon_allowance + title_w + 24).max(metrics.container_min_w),
            grid,
        );
        containers.insert(
            c.id.clone(),
            SceneContainer {
                id: c.id.clone(),
                label: c.label.clone(),
                parent: c.parent.clone(),
                depth,
                has_icon,
                header_h,
                header_min_w,
                title_w,
                collapsed: ov.collapsed,
                ov,
            },
        );
    }

    // Build visible nodes & measure 2-rect footprints (P2).
    let mut nodes: BTreeMap<String, SceneNode> = BTreeMap::new();
    for n in &page.topology.nodes {
        if let Some(anc) = highest_collapsed_ancestor(
            n.parent.as_deref(),
            &collapsed_containers,
            &container_parent_map,
            limits.max_nesting_depth,
        ) {
            hidden_ids.insert(n.id.clone());
            visible_ancestor_of.insert(n.id.clone(), anc);
            continue;
        }
        let ov = overrides.nodes.get(&n.id).cloned().unwrap_or_default();
        let default_body = metrics.default_node_body_size(&n.kind);
        let body_w = ov.w.unwrap_or(default_body.w);
        let body_h = ov.h.unwrap_or(default_body.h);
        let body_size = IntSize::new(body_w, body_h);
        let label_position = ov.label_position.unwrap_or(LabelPosition::Bottom);

        let wrapped_label = wrap_text(
            &n.label,
            metrics.label_max_width,
            metrics.label_font_size,
            metrics.label_line_height,
            limits.max_label_lines,
            measurer,
        );
        if wrapped_label.widened {
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_LABEL_TOO_LONG,
                format!("topology.nodes.{}.label", n.id),
                format!(
                    "node '{}' label exceeded {} lines and was widened to avoid truncation",
                    n.id, limits.max_label_lines
                ),
            ));
        }

        let wrapped_sub = match n.subtitle.as_deref() {
            Some(sub) if !sub.trim().is_empty() => wrap_text(
                sub,
                metrics.label_max_width,
                metrics.subtitle_font_size,
                metrics.label_line_height,
                limits.max_label_lines,
                measurer,
            ),
            _ => crate::text::WrappedText {
                lines: Vec::new(),
                width: 0,
                height: 0,
                widened: false,
            },
        };
        if wrapped_sub.widened {
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_LABEL_TOO_LONG,
                format!("topology.nodes.{}.subtitle", n.id),
                format!(
                    "node '{}' subtitle exceeded {} lines and was widened to avoid truncation",
                    n.id, limits.max_label_lines
                ),
            ));
        }

        let label_w = wrapped_label.width.max(wrapped_sub.width);
        let label_h = wrapped_label.height.saturating_add(wrapped_sub.height);

        let (
            label_size,
            footprint_size,
            body_offset_x,
            body_offset_y,
            label_offset_x,
            label_offset_y,
        ) = compute_node_footprint(
            body_size,
            IntSize::new(label_w, label_h),
            label_position,
            &metrics,
            grid,
        );

        nodes.insert(
            n.id.clone(),
            SceneNode {
                id: n.id.clone(),
                parent: n.parent.clone(),
                body_size,
                label_size,
                label_lines: wrapped_label.lines,
                subtitle_lines: wrapped_sub.lines,
                label_position,
                footprint_size,
                body_offset_x,
                body_offset_y,
                label_offset_x,
                label_offset_y,
                ov,
            },
        );
    }

    // Build edges with collapsed-endpoint lifting.
    let mut edges: BTreeMap<String, SceneEdge> = BTreeMap::new();
    for e in &page.topology.edges {
        let eff_from = visible_ancestor_of
            .get(&e.from)
            .cloned()
            .unwrap_or_else(|| e.from.clone());
        let eff_to = visible_ancestor_of
            .get(&e.to)
            .cloned()
            .unwrap_or_else(|| e.to.clone());

        // If both original endpoints were hidden inside the SAME collapsed container, hide this edge.
        if hidden_ids.contains(&e.from) && hidden_ids.contains(&e.to) && eff_from == eff_to {
            hidden_ids.insert(e.id.clone());
            continue;
        }

        let ov = overrides.edges.get(&e.id).cloned().unwrap_or_default();
        let (label_lines, label_size) = match e.label.as_deref() {
            Some(text) if !text.trim().is_empty() => {
                let w = wrap_text(
                    text,
                    metrics.label_max_width,
                    metrics.label_font_size,
                    metrics.label_line_height,
                    limits.max_label_lines,
                    measurer,
                );
                if w.widened {
                    diagnostics.push(ValidationIssue::warning(
                        codes::LAYOUT_LABEL_TOO_LONG,
                        format!("topology.edges.{}.label", e.id),
                        format!(
                            "edge '{}' label exceeded {} lines and was widened",
                            e.id, limits.max_label_lines
                        ),
                    ));
                }
                let sz = IntSize::new(
                    snap_up_to_grid(w.width + 8, grid),
                    snap_up_to_grid(w.height + 4, grid),
                );
                (w.lines, sz)
            }
            _ => (Vec::new(), IntSize::ZERO),
        };

        edges.insert(
            e.id.clone(),
            SceneEdge {
                id: e.id.clone(),
                from: e.from.clone(),
                to: e.to.clone(),
                effective_from: eff_from,
                effective_to: eff_to,
                label: e.label.clone(),
                label_lines,
                label_size,
                ov,
            },
        );
    }

    // Build annotations.
    let mut annotations: BTreeMap<String, SceneAnnotation> = BTreeMap::new();
    for a in &page.topology.annotations {
        if highest_collapsed_ancestor(
            a.parent.as_deref(),
            &collapsed_containers,
            &container_parent_map,
            limits.max_nesting_depth,
        )
        .is_some()
        {
            hidden_ids.insert(a.id.clone());
            continue;
        }
        let ov = overrides
            .annotations
            .get(&a.id)
            .cloned()
            .unwrap_or_default();
        let wrapped = wrap_text(
            &a.text,
            ov.w.unwrap_or(metrics.annotation_default_w),
            metrics.label_font_size,
            metrics.label_line_height,
            limits.max_label_lines,
            measurer,
        );
        let w = ov.w.unwrap_or_else(|| {
            snap_up_to_grid((wrapped.width + 16).max(metrics.annotation_default_w), grid)
        });
        let h = ov.h.unwrap_or_else(|| {
            snap_up_to_grid(
                (wrapped.height + 12).max(metrics.annotation_default_h),
                grid,
            )
        });
        annotations.insert(
            a.id.clone(),
            SceneAnnotation {
                id: a.id.clone(),
                parent: a.parent.clone(),
                attach_to: a.attach_to.clone(),
                lines: wrapped.lines,
                size: IntSize::new(w, h),
                ov,
            },
        );
    }

    Ok(Scene {
        page_id: page.id.clone(),
        direction: page.direction,
        grid,
        metrics,
        containers,
        nodes,
        edges,
        annotations,
        hidden_ids,
    })
}

fn highest_collapsed_ancestor(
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

fn compute_container_depth(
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

fn compute_node_footprint(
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
