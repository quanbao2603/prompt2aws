//! P4.9 & P5: Deterministic shelf component packing, bottom-up container sizing,
//! and top-down absolute placement.

use std::collections::BTreeMap;

use p2a_schema::ValidationIssue;

use crate::codes;
use crate::error::LayoutError;
use crate::geometry::{snap_up_to_grid, IntPoint, IntRect, IntSize};
use crate::hierarchy::{Hierarchy, ScopeKey};
use crate::layered::{layout_scope_components, ComponentPlacement, ScopeLayoutRequest};
use crate::limits::{CancelGuard, LayoutLimits};
use crate::metrics::LayoutMetrics;
use crate::pipeline::shelf::{pack_components_shelf, PackedScope};
use crate::result::{ContainerGeometry, NodeGeometry};
use crate::scene::{place_label_relative_to_body, Scene, SceneContainer};

#[derive(Debug, Clone)]
pub struct PlacedGeometry {
    pub containers: BTreeMap<String, ContainerGeometry>,
    pub nodes: BTreeMap<String, NodeGeometry>,
    pub sweeps_run: usize,
}

struct BottomUpState<'a> {
    scene: &'a Scene,
    hierarchy: &'a Hierarchy,
    limits: &'a LayoutLimits,
    cancel: &'a CancelGuard<'a>,
    child_sizes: BTreeMap<String, IntSize>,
    scope_layouts: BTreeMap<ScopeKey, PackedScope>,
    sweeps_run: usize,
}

/// Runs P4 + P5: bottom-up sizing for all containers, then top-down absolute placement.
pub fn compute_hierarchical_placement(
    scene: &Scene,
    hierarchy: &Hierarchy,
    limits: &LayoutLimits,
    cancel: &CancelGuard<'_>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Result<PlacedGeometry, LayoutError> {
    let mut child_sizes: BTreeMap<String, IntSize> = BTreeMap::new();
    for (id, node) in &scene.nodes {
        child_sizes.insert(id.clone(), node.footprint_size);
    }

    let mut state = BottomUpState {
        scene,
        hierarchy,
        limits,
        cancel,
        child_sizes,
        scope_layouts: BTreeMap::new(),
        sweeps_run: 0,
    };

    // Bottom-up (leaves -> outer containers)
    for cid in &hierarchy.containers_post_order {
        cancel.check()?;
        size_container_bottom_up(cid, &mut state, diagnostics)?;
    }

    // Root scope: keep fully-pinned standalone components out of unpinned shelf packing so
    // adding/dragging a pinned root node (e.g. `amazon_ec2_1`) never shifts unpinned containers.
    let root_children = hierarchy
        .children_by_scope
        .get(&None)
        .map_or(&[][..], Vec::as_slice);
    let root_lifted = hierarchy
        .lifted_edges_by_scope
        .get(&None)
        .map_or(&[][..], Vec::as_slice);
    let empty_flows = BTreeMap::new();
    let root_boundary_flows = hierarchy
        .boundary_flows_by_scope
        .get(&None)
        .unwrap_or(&empty_flows);
    let root_layered = layout_scope_components(&ScopeLayoutRequest {
        children: root_children,
        child_sizes: &state.child_sizes,
        lifted_edges: root_lifted,
        boundary_flows: root_boundary_flows,
        scene_edges: &scene.edges,
        direction: scene.direction,
        metrics: &scene.metrics,
        grid: scene.grid,
        limits,
        cancel,
    })?;
    state.sweeps_run = state.sweeps_run.saturating_add(root_layered.sweeps_run);
    let (pinned_root, unpinned_root): (Vec<_>, Vec<_>) = root_layered
        .components
        .into_iter()
        .partition(|c| is_fully_pinned_component(c, scene));
    let mut root_packed =
        pack_components_shelf(&unpinned_root, scene.metrics.component_gap, scene.grid);
    for comp in pinned_root {
        for (id, rel) in comp.positions {
            root_packed.child_positions.insert(id, rel);
        }
    }
    state.scope_layouts.insert(None, root_packed);

    place_scopes_top_down(&state)
}

fn is_fully_pinned_component(comp: &ComponentPlacement, scene: &Scene) -> bool {
    !comp.positions.is_empty()
        && comp.positions.keys().all(|id| {
            scene
                .nodes
                .get(id)
                .is_some_and(|n| n.ov.pinned && n.ov.x.is_some() && n.ov.y.is_some())
                || scene
                    .containers
                    .get(id)
                    .is_some_and(|c| c.ov.pinned && c.ov.x.is_some() && c.ov.y.is_some())
        })
}

fn size_container_bottom_up(
    cid: &str,
    state: &mut BottomUpState<'_>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Result<(), LayoutError> {
    let scene = state.scene;
    let sc = scene
        .containers
        .get(cid)
        .ok_or(LayoutError::InternalInvariant {
            detail: "container missing from scene during bottom-up pass",
        })?;

    if sc.collapsed {
        let size = collapsed_container_size(sc, &scene.metrics, scene.grid);
        state.child_sizes.insert(cid.to_string(), size);
        state.scope_layouts.insert(
            Some(cid.to_string()),
            PackedScope {
                size: IntSize::ZERO,
                child_positions: BTreeMap::new(),
            },
        );
        return Ok(());
    }

    let scope_key = Some(cid.to_string());
    let children = state
        .hierarchy
        .children_by_scope
        .get(&scope_key)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let lifted = state
        .hierarchy
        .lifted_edges_by_scope
        .get(&scope_key)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);

    // Chặng 2F.1 (D10): honor explicit per-container FlowDirection override while preserving
    // page default direction whenever `direction` is unset (zero regression on 2B baselines).
    let scope_direction = sc.ov.direction.unwrap_or(scene.direction);
    let empty_flows = BTreeMap::new();
    let boundary_flows = state
        .hierarchy
        .boundary_flows_by_scope
        .get(&scope_key)
        .unwrap_or(&empty_flows);
    let layered = layout_scope_components(&ScopeLayoutRequest {
        children,
        child_sizes: &state.child_sizes,
        lifted_edges: lifted,
        boundary_flows,
        scene_edges: &scene.edges,
        direction: scope_direction,
        metrics: &scene.metrics,
        grid: scene.grid,
        limits: state.limits,
        cancel: state.cancel,
    })?;
    state.sweeps_run = state.sweeps_run.saturating_add(layered.sweeps_run);

    let packed =
        pack_components_shelf(&layered.components, scene.metrics.component_gap, scene.grid);
    let final_size = resolve_container_size(cid, sc, packed.size, scene, diagnostics);

    state.child_sizes.insert(cid.to_string(), final_size);
    state.scope_layouts.insert(scope_key, packed);
    Ok(())
}

fn collapsed_container_size(sc: &SceneContainer, metrics: &LayoutMetrics, grid: i32) -> IntSize {
    let w = snap_up_to_grid(
        sc.header_min_w
            .max(sc.ov.min_w.unwrap_or(0))
            .max(metrics.collapsed_min_w),
        grid,
    );
    let h = snap_up_to_grid(
        sc.header_h
            .saturating_add(metrics.collapsed_body_h)
            .max(sc.ov.min_h.unwrap_or(0)),
        grid,
    );
    IntSize::new(w, h)
}

fn resolve_container_size(
    cid: &str,
    sc: &SceneContainer,
    packed_size: IntSize,
    scene: &Scene,
    diagnostics: &mut Vec<ValidationIssue>,
) -> IntSize {
    let pad = scene.metrics.container_padding;
    let mut content_w = packed_size.w;
    let mut content_h = packed_size.h;
    for ann in scene.annotations.values() {
        if !ann.ov.pinned && ann.parent.as_deref() == Some(cid) {
            content_w = content_w.max(ann.size.w);
            content_h = content_h.max(ann.size.h);
        }
    }
    let req_w = snap_up_to_grid(
        content_w
            .saturating_add(pad * 2)
            .max(sc.header_min_w)
            .max(scene.metrics.container_min_w),
        scene.grid,
    );
    let req_h = snap_up_to_grid(
        sc.header_h
            .saturating_add(content_h)
            .saturating_add(pad * 2)
            .max(scene.metrics.container_min_h),
        scene.grid,
    );

    let final_w = apply_min_dim(cid, "w", "width", sc.ov.min_w, req_w, diagnostics);
    let final_h = apply_min_dim(cid, "h", "height", sc.ov.min_h, req_h, diagnostics);
    IntSize::new(final_w, final_h)
}

fn apply_min_dim(
    cid: &str,
    field: &str,
    label: &str,
    override_val: Option<i32>,
    required: i32,
    diagnostics: &mut Vec<ValidationIssue>,
) -> i32 {
    match override_val {
        Some(ov) if ov < required => {
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_PINNED_SIZE_GROWN,
                format!("layout_overrides.containers.{cid}.{field}"),
                format!("container '{cid}' override {label} {ov} was grown to {required} to enclose content"),
            ));
            required
        }
        Some(ov) => ov,
        None => required,
    }
}

fn place_scopes_top_down(state: &BottomUpState<'_>) -> Result<PlacedGeometry, LayoutError> {
    let mut containers: BTreeMap<String, ContainerGeometry> = BTreeMap::new();
    let mut nodes: BTreeMap<String, NodeGeometry> = BTreeMap::new();

    // Place root children starting at (page_margin, page_margin).
    let root_origin = IntPoint::new(
        state.scene.metrics.page_margin,
        state.scene.metrics.page_margin,
    );
    place_scope_children(&None, root_origin, state, &mut containers, &mut nodes)?;

    // Place descendants of every container in pre-order (outermost first).
    for cid in &state.hierarchy.containers_pre_order {
        state.cancel.check()?;
        let Some(cg) = containers.get(cid) else {
            continue;
        };
        let content_origin = IntPoint::new(cg.content_rect.x, cg.content_rect.y);
        place_scope_children(
            &Some(cid.clone()),
            content_origin,
            state,
            &mut containers,
            &mut nodes,
        )?;
    }

    Ok(PlacedGeometry {
        containers,
        nodes,
        sweeps_run: state.sweeps_run,
    })
}

fn place_scope_children(
    scope: &ScopeKey,
    base_origin: IntPoint,
    state: &BottomUpState<'_>,
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
) -> Result<(), LayoutError> {
    let bound = state.limits.coord_bound;
    if let Some(packed) = state.scope_layouts.get(scope) {
        for (id, &rel) in &packed.child_positions {
            let origin = base_origin.translate_checked(rel.x, rel.y, bound)?;
            place_entity(
                id,
                origin,
                state.scene,
                &state.child_sizes,
                bound,
                containers,
                nodes,
            )?;
        }
    }
    Ok(())
}

pub fn build_container_geometry(
    sc: &SceneContainer,
    outer_rect: IntRect,
    metrics: &LayoutMetrics,
) -> ContainerGeometry {
    let header_rect = IntRect::new(outer_rect.x, outer_rect.y, outer_rect.w, sc.header_h);
    let icon_rect = if sc.has_icon {
        let sz = metrics.container_header_icon_size;
        let iy = outer_rect.y.saturating_add((sc.header_h - sz).max(0) / 2);
        Some(IntRect::new(outer_rect.x.saturating_add(8), iy, sz, sz))
    } else {
        None
    };
    let title_x = match icon_rect {
        Some(ir) => ir.right().saturating_add(8),
        None => outer_rect.x.saturating_add(10),
    };
    let title_w = sc
        .title_w
        .min(outer_rect.right().saturating_sub(title_x).max(0));
    let title_rect = IntRect::new(
        title_x,
        outer_rect.y.saturating_add(4),
        title_w,
        (sc.header_h - 8).max(12),
    );
    let pad = if sc.collapsed {
        0
    } else {
        metrics.container_padding
    };
    let content_rect = IntRect::new(
        outer_rect.x.saturating_add(pad),
        outer_rect.y.saturating_add(sc.header_h).saturating_add(pad),
        outer_rect.w.saturating_sub(pad * 2).max(0),
        outer_rect
            .h
            .saturating_sub(sc.header_h)
            .saturating_sub(pad * 2)
            .max(0),
    );

    ContainerGeometry {
        id: sc.id.clone(),
        parent: sc.parent.clone(),
        depth: sc.depth,
        outer_rect,
        header_rect,
        icon_rect,
        title_rect,
        content_rect,
        collapsed: sc.collapsed,
        pinned: sc.ov.pinned,
        ports: Vec::new(),
    }
}

fn place_entity(
    id: &str,
    origin: IntPoint,
    scene: &Scene,
    child_sizes: &BTreeMap<String, IntSize>,
    bound: i32,
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
) -> Result<(), LayoutError> {
    if let Some(sc) = scene.containers.get(id) {
        let sz = child_sizes.get(id).copied().unwrap_or(IntSize::ZERO);
        let outer = IntRect::new_checked(origin.x, origin.y, sz.w, sz.h, bound)?;
        containers.insert(
            id.to_string(),
            build_container_geometry(sc, outer, &scene.metrics),
        );
    } else if let Some(sn) = scene.nodes.get(id) {
        let bx = origin.x.saturating_add(sn.body_offset_x);
        let by = origin.y.saturating_add(sn.body_offset_y);
        let body_rect = IntRect::new_checked(bx, by, sn.body_size.w, sn.body_size.h, bound)?;
        let label_rect = place_label_relative_to_body(sn, body_rect);
        nodes.insert(
            id.to_string(),
            NodeGeometry {
                id: sn.id.clone(),
                parent: sn.parent.clone(),
                body_rect,
                label_rect,
                label_lines: sn.label_lines.clone(),
                subtitle_lines: sn.subtitle_lines.clone(),
                label_position: sn.label_position,
                pinned: sn.ov.pinned,
                ports: Vec::new(),
            },
        );
    }
    Ok(())
}
