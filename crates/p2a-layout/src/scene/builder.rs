//! Scene builder: limit checks, collapse visibility resolution, and 2-rect footprint sizing.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::LabelPosition;
use p2a_schema::{ArchitecturePage, ValidationIssue};

use crate::codes;
use crate::error::LayoutError;
use crate::geometry::{snap_up_to_grid, IntSize};
use crate::limits::LayoutLimits;
use crate::metrics::{container_has_header_icon, LayoutMetrics};
use crate::overrides::ParsedOverrides;
use crate::text::{
    edge_label_chip_outer_size, wrap_edge_label_bounded, wrap_text, TextMeasurer, WrappedText,
    EDGE_LABEL_FONT_SIZE, EDGE_LABEL_LINE_HEIGHT, EDGE_LABEL_MAX_CONTENT_WIDTH,
    EDGE_LABEL_MAX_LINES,
};

use super::{
    compute_container_depth, compute_node_footprint, highest_collapsed_ancestor, Scene,
    SceneAnnotation, SceneContainer, SceneEdge, SceneNode,
};

struct BuildCtx<'a> {
    page: &'a ArchitecturePage,
    overrides: &'a ParsedOverrides,
    metrics: &'a LayoutMetrics,
    grid: i32,
    limits: &'a LayoutLimits,
    measurer: &'a dyn TextMeasurer,
    container_parent_map: BTreeMap<String, Option<String>>,
    collapsed_containers: BTreeSet<String>,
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
    check_topology_limits(page, limits)?;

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

    let ctx = BuildCtx {
        page,
        overrides,
        metrics: &metrics,
        grid,
        limits,
        measurer,
        container_parent_map,
        collapsed_containers,
    };

    let mut hidden_ids: BTreeSet<String> = BTreeSet::new();
    let mut visible_ancestor_of: BTreeMap<String, String> = BTreeMap::new();

    let containers = build_containers(&ctx, &mut hidden_ids, &mut visible_ancestor_of)?;
    let nodes = build_nodes(&ctx, &mut hidden_ids, &mut visible_ancestor_of, diagnostics);
    let edges = build_edges(&ctx, &mut hidden_ids, &visible_ancestor_of, diagnostics);
    let annotations = build_annotations(&ctx, &mut hidden_ids);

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

fn check_topology_limits(
    page: &ArchitecturePage,
    limits: &LayoutLimits,
) -> Result<(), LayoutError> {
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
    Ok(())
}

fn build_containers(
    ctx: &BuildCtx<'_>,
    hidden_ids: &mut BTreeSet<String>,
    visible_ancestor_of: &mut BTreeMap<String, String>,
) -> Result<BTreeMap<String, SceneContainer>, LayoutError> {
    let mut containers: BTreeMap<String, SceneContainer> = BTreeMap::new();
    for c in &ctx.page.topology.containers {
        let depth = compute_container_depth(
            &c.id,
            &ctx.container_parent_map,
            ctx.limits.max_nesting_depth,
        )?;
        if let Some(anc) = highest_collapsed_ancestor(
            c.parent.as_deref(),
            &ctx.collapsed_containers,
            &ctx.container_parent_map,
            ctx.limits.max_nesting_depth,
        ) {
            hidden_ids.insert(c.id.clone());
            visible_ancestor_of.insert(c.id.clone(), anc);
            continue;
        }
        let ov = ctx
            .overrides
            .containers
            .get(&c.id)
            .cloned()
            .unwrap_or_default();
        let has_icon = container_has_header_icon(c);
        let header_h = ctx.metrics.header_height(has_icon);
        let title_w = ctx
            .measurer
            .measure_line_width(&c.label, ctx.metrics.label_font_size);
        let icon_allowance = if has_icon {
            ctx.metrics.container_header_icon_size + 8
        } else {
            0
        };
        let header_min_w = snap_up_to_grid(
            (icon_allowance + title_w + 24).max(ctx.metrics.container_min_w),
            ctx.grid,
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
    Ok(containers)
}

fn build_nodes(
    ctx: &BuildCtx<'_>,
    hidden_ids: &mut BTreeSet<String>,
    visible_ancestor_of: &mut BTreeMap<String, String>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> BTreeMap<String, SceneNode> {
    let mut nodes: BTreeMap<String, SceneNode> = BTreeMap::new();
    for n in &ctx.page.topology.nodes {
        if let Some(anc) = highest_collapsed_ancestor(
            n.parent.as_deref(),
            &ctx.collapsed_containers,
            &ctx.container_parent_map,
            ctx.limits.max_nesting_depth,
        ) {
            hidden_ids.insert(n.id.clone());
            visible_ancestor_of.insert(n.id.clone(), anc);
            continue;
        }
        let ov = ctx.overrides.nodes.get(&n.id).cloned().unwrap_or_default();
        let default_body = ctx.metrics.default_node_body_size(&n.kind);
        let body_size = IntSize::new(
            ov.w.unwrap_or(default_body.w),
            ov.h.unwrap_or(default_body.h),
        );
        let label_position = ov.label_position.unwrap_or(LabelPosition::Bottom);

        let wrapped_label = wrap_text(
            &n.label,
            ctx.metrics.label_max_width,
            ctx.metrics.label_font_size,
            ctx.metrics.label_line_height,
            ctx.limits.max_label_lines,
            ctx.measurer,
        );
        if wrapped_label.widened {
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_LABEL_TOO_LONG,
                format!("topology.nodes.{}.label", n.id),
                format!(
                    "node '{}' label exceeded {} lines and was widened to avoid truncation",
                    n.id, ctx.limits.max_label_lines
                ),
            ));
        }

        let wrapped_sub = match n.subtitle.as_deref() {
            Some(sub) if !sub.trim().is_empty() => wrap_text(
                sub,
                ctx.metrics.label_max_width,
                ctx.metrics.subtitle_font_size,
                ctx.metrics.label_line_height,
                ctx.limits.max_label_lines,
                ctx.measurer,
            ),
            _ => WrappedText {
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
                    n.id, ctx.limits.max_label_lines
                ),
            ));
        }

        let label_w = wrapped_label.width.max(wrapped_sub.width);
        let label_h = wrapped_label.height.saturating_add(wrapped_sub.height);
        let fp = compute_node_footprint(
            body_size,
            IntSize::new(label_w, label_h),
            label_position,
            ctx.metrics,
            ctx.grid,
        );

        nodes.insert(
            n.id.clone(),
            SceneNode {
                id: n.id.clone(),
                parent: n.parent.clone(),
                body_size,
                label_size: fp.0,
                label_lines: wrapped_label.lines,
                subtitle_lines: wrapped_sub.lines,
                label_position,
                footprint_size: fp.1,
                body_offset_x: fp.2,
                body_offset_y: fp.3,
                label_offset_x: fp.4,
                label_offset_y: fp.5,
                ov,
            },
        );
    }
    nodes
}

fn build_edges(
    ctx: &BuildCtx<'_>,
    hidden_ids: &mut BTreeSet<String>,
    visible_ancestor_of: &BTreeMap<String, String>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> BTreeMap<String, SceneEdge> {
    let mut edges: BTreeMap<String, SceneEdge> = BTreeMap::new();
    for e in &ctx.page.topology.edges {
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

        let ov = ctx.overrides.edges.get(&e.id).cloned().unwrap_or_default();
        let (label_lines, label_size, label_truncated) = match e.label.as_deref() {
            Some(text) if !text.trim().is_empty() => {
                let w = wrap_edge_label_bounded(
                    text,
                    EDGE_LABEL_MAX_CONTENT_WIDTH,
                    EDGE_LABEL_FONT_SIZE,
                    EDGE_LABEL_LINE_HEIGHT,
                    EDGE_LABEL_MAX_LINES,
                    ctx.measurer,
                );
                if w.truncated {
                    diagnostics.push(ValidationIssue::warning(
                        codes::LAYOUT_EDGE_LABEL_TRUNCATED,
                        format!("topology.edges.{}.label", e.id),
                        format!(
                            "edge '{}' label exceeded {}px x {} lines and was ellipsized on render",
                            e.id, EDGE_LABEL_MAX_CONTENT_WIDTH, EDGE_LABEL_MAX_LINES
                        ),
                    ));
                }
                let sz = edge_label_chip_outer_size(w.content_width, w.content_height, ctx.grid);
                (w.lines, sz, w.truncated)
            }
            _ => (Vec::new(), IntSize::ZERO, false),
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
                label_truncated,
                ov,
            },
        );
    }
    edges
}

fn build_annotations(
    ctx: &BuildCtx<'_>,
    hidden_ids: &mut BTreeSet<String>,
) -> BTreeMap<String, SceneAnnotation> {
    let mut annotations: BTreeMap<String, SceneAnnotation> = BTreeMap::new();
    for a in &ctx.page.topology.annotations {
        if highest_collapsed_ancestor(
            a.parent.as_deref(),
            &ctx.collapsed_containers,
            &ctx.container_parent_map,
            ctx.limits.max_nesting_depth,
        )
        .is_some()
        {
            hidden_ids.insert(a.id.clone());
            continue;
        }
        let ov = ctx
            .overrides
            .annotations
            .get(&a.id)
            .cloned()
            .unwrap_or_default();
        let wrapped = wrap_text(
            &a.text,
            ov.w.unwrap_or(ctx.metrics.annotation_default_w),
            ctx.metrics.label_font_size,
            ctx.metrics.label_line_height,
            ctx.limits.max_label_lines,
            ctx.measurer,
        );
        let w = ov.w.unwrap_or_else(|| {
            snap_up_to_grid(
                (wrapped.width + 16).max(ctx.metrics.annotation_default_w),
                ctx.grid,
            )
        });
        let h = ov.h.unwrap_or_else(|| {
            snap_up_to_grid(
                (wrapped.height + 12).max(ctx.metrics.annotation_default_h),
                ctx.grid,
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
    annotations
}
