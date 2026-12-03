//! P4.9 & P5: Deterministic shelf component packing, bottom-up container sizing,
//! and top-down absolute placement.

use std::collections::BTreeMap;

use p2a_schema::ValidationIssue;

use crate::codes;
use crate::error::LayoutError;
use crate::geometry::{snap_up_to_grid, IntPoint, IntRect, IntSize};
use crate::hierarchy::{Hierarchy, ScopeKey};
use crate::layered::{layout_scope_components, ComponentPlacement};
use crate::limits::{CancelGuard, LayoutLimits};
use crate::result::{ContainerGeometry, NodeGeometry};
use crate::scene::{place_label_relative_to_body, Scene};

#[derive(Debug, Clone)]
pub struct PackedScope {
    pub size: IntSize,
    pub child_positions: BTreeMap<String, IntPoint>,
}

#[derive(Debug, Clone)]
pub struct PlacedGeometry {
    pub containers: BTreeMap<String, ContainerGeometry>,
    pub nodes: BTreeMap<String, NodeGeometry>,
    pub sweeps_run: usize,
}

/// Packs connected components onto horizontal shelves targeting ~16:10 aspect ratio.
pub fn pack_components_shelf(
    components: &[ComponentPlacement],
    gap: i32,
    grid: i32,
) -> PackedScope {
    if components.is_empty() {
        return PackedScope {
            size: IntSize::ZERO,
            child_positions: BTreeMap::new(),
        };
    }

    let max_comp_w = components.iter().map(|c| c.size.w).max().unwrap_or(0);
    let total_area: u64 = components
        .iter()
        .map(|c| {
            let w = (c.size.w.saturating_add(gap)).max(1) as u64;
            let h = (c.size.h.saturating_add(gap)).max(1) as u64;
            w.saturating_mul(h)
        })
        .sum();
    // Target width ~= sqrt(total_area * 16 / 10) computed purely in integer arithmetic.
    let target_w_u64 = isqrt_u64(total_area.saturating_mul(16) / 10);
    let target_row_w = i32::try_from(target_w_u64)
        .unwrap_or(max_comp_w)
        .max(max_comp_w);

    let mut child_positions: BTreeMap<String, IntPoint> = BTreeMap::new();
    let mut cursor_x = 0i32;
    let mut cursor_y = 0i32;
    let mut row_h = 0i32;
    let mut total_w = 0i32;

    for comp in components {
        if cursor_x > 0 && cursor_x.saturating_add(comp.size.w) > target_row_w {
            cursor_x = 0;
            cursor_y = snap_up_to_grid(cursor_y.saturating_add(row_h).saturating_add(gap), grid);
            row_h = 0;
        }
        for (id, &rel) in &comp.positions {
            child_positions.insert(
                id.clone(),
                IntPoint::new(
                    cursor_x.saturating_add(rel.x),
                    cursor_y.saturating_add(rel.y),
                ),
            );
        }
        total_w = total_w.max(cursor_x.saturating_add(comp.size.w));
        row_h = row_h.max(comp.size.h);
        cursor_x = snap_up_to_grid(
            cursor_x.saturating_add(comp.size.w).saturating_add(gap),
            grid,
        );
    }

    let total_h = cursor_y.saturating_add(row_h);
    PackedScope {
        size: IntSize::new(total_w, total_h),
        child_positions,
    }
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

    let mut scope_layouts: BTreeMap<ScopeKey, PackedScope> = BTreeMap::new();
    let mut sweeps_run = 0usize;

    // Bottom-up (leaves -> outer containers)
    for cid in &hierarchy.containers_post_order {
        cancel.check()?;
        let sc = scene
            .containers
            .get(cid)
            .ok_or(LayoutError::InternalInvariant {
                detail: "container missing from scene during bottom-up pass",
            })?;

        if sc.collapsed {
            let w = snap_up_to_grid(
                sc.header_min_w
                    .max(sc.ov.min_w.unwrap_or(0))
                    .max(scene.metrics.collapsed_min_w),
                scene.grid,
            );
            let h = snap_up_to_grid(
                sc.header_h
                    .saturating_add(scene.metrics.collapsed_body_h)
                    .max(sc.ov.min_h.unwrap_or(0)),
                scene.grid,
            );
            child_sizes.insert(cid.clone(), IntSize::new(w, h));
            scope_layouts.insert(
                Some(cid.clone()),
                PackedScope {
                    size: IntSize::ZERO,
                    child_positions: BTreeMap::new(),
                },
            );
            continue;
        }

        let scope_key = Some(cid.clone());
        let children = hierarchy
            .children_by_scope
            .get(&scope_key)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        let lifted = hierarchy
            .lifted_edges_by_scope
            .get(&scope_key)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);

        // Chặng 2F.1 (D10): honor explicit per-container FlowDirection override while preserving
        // page default direction whenever `direction` is unset (zero regression on 2B baselines).
        let scope_direction = sc.ov.direction.unwrap_or(scene.direction);
        let layered = layout_scope_components(
            children,
            &child_sizes,
            lifted,
            scope_direction,
            &scene.metrics,
            scene.grid,
            limits,
            cancel,
        )?;
        sweeps_run = sweeps_run.saturating_add(layered.sweeps_run);

        let packed =
            pack_components_shelf(&layered.components, scene.metrics.component_gap, scene.grid);
        let pad = scene.metrics.container_padding;

        let req_w = snap_up_to_grid(
            packed
                .size
                .w
                .saturating_add(pad * 2)
                .max(sc.header_min_w)
                .max(scene.metrics.container_min_w),
            scene.grid,
        );
        let req_h = snap_up_to_grid(
            sc.header_h
                .saturating_add(packed.size.h)
                .saturating_add(pad * 2)
                .max(scene.metrics.container_min_h),
            scene.grid,
        );

        let final_w = match sc.ov.min_w {
            Some(ov_w) if ov_w < req_w => {
                diagnostics.push(ValidationIssue::warning(
                    codes::LAYOUT_PINNED_SIZE_GROWN,
                    format!("layout_overrides.containers.{cid}.w"),
                    format!(
                        "container '{cid}' override width {ov_w} was grown to {req_w} to enclose content"
                    ),
                ));
                req_w
            }
            Some(ov_w) => ov_w,
            None => req_w,
        };
        let final_h = match sc.ov.min_h {
            Some(ov_h) if ov_h < req_h => {
                diagnostics.push(ValidationIssue::warning(
                    codes::LAYOUT_PINNED_SIZE_GROWN,
                    format!("layout_overrides.containers.{cid}.h"),
                    format!(
                        "container '{cid}' override height {ov_h} was grown to {req_h} to enclose content"
                    ),
                ));
                req_h
            }
            Some(ov_h) => ov_h,
            None => req_h,
        };

        child_sizes.insert(cid.clone(), IntSize::new(final_w, final_h));
        scope_layouts.insert(scope_key, packed);
    }

    // Root scope
    let root_children = hierarchy
        .children_by_scope
        .get(&None)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let root_lifted = hierarchy
        .lifted_edges_by_scope
        .get(&None)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let root_layered = layout_scope_components(
        root_children,
        &child_sizes,
        root_lifted,
        scene.direction,
        &scene.metrics,
        scene.grid,
        limits,
        cancel,
    )?;
    sweeps_run = sweeps_run.saturating_add(root_layered.sweeps_run);
    let root_packed = pack_components_shelf(
        &root_layered.components,
        scene.metrics.component_gap,
        scene.grid,
    );
    scope_layouts.insert(None, root_packed);

    // Top-down absolute placement.
    let mut containers: BTreeMap<String, ContainerGeometry> = BTreeMap::new();
    let mut nodes: BTreeMap<String, NodeGeometry> = BTreeMap::new();
    let bound = limits.coord_bound;

    // Place root children starting at (page_margin, page_margin).
    let root_origin = IntPoint::new(scene.metrics.page_margin, scene.metrics.page_margin);
    if let Some(packed) = scope_layouts.get(&None) {
        for (id, &rel) in &packed.child_positions {
            let origin = root_origin.translate_checked(rel.x, rel.y, bound)?;
            place_entity(
                id,
                origin,
                scene,
                &child_sizes,
                bound,
                &mut containers,
                &mut nodes,
            )?;
        }
    }

    // Place descendants of every container in pre-order (outermost first).
    for cid in &hierarchy.containers_pre_order {
        cancel.check()?;
        let content_origin = match containers.get(cid) {
            Some(cg) => IntPoint::new(cg.content_rect.x, cg.content_rect.y),
            None => continue,
        };
        if let Some(packed) = scope_layouts.get(&Some(cid.clone())) {
            for (child_id, &rel) in &packed.child_positions {
                let origin = content_origin.translate_checked(rel.x, rel.y, bound)?;
                place_entity(
                    child_id,
                    origin,
                    scene,
                    &child_sizes,
                    bound,
                    &mut containers,
                    &mut nodes,
                )?;
            }
        }
    }

    Ok(PlacedGeometry {
        containers,
        nodes,
        sweeps_run,
    })
}

pub fn build_container_geometry(
    sc: &crate::scene::SceneContainer,
    outer_rect: IntRect,
    metrics: &crate::metrics::LayoutMetrics,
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
    let pad = metrics.container_padding;
    let content_rect = if sc.collapsed {
        IntRect::new(
            outer_rect.x,
            outer_rect.y.saturating_add(sc.header_h),
            outer_rect.w,
            outer_rect.h.saturating_sub(sc.header_h).max(0),
        )
    } else {
        IntRect::new(
            outer_rect.x.saturating_add(pad),
            outer_rect.y.saturating_add(sc.header_h).saturating_add(pad),
            outer_rect.w.saturating_sub(pad * 2).max(0),
            outer_rect
                .h
                .saturating_sub(sc.header_h)
                .saturating_sub(pad * 2)
                .max(0),
        )
    };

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

fn isqrt_u64(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    let mut x = n;
    let mut y = x.div_ceil(2);
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    x
}
