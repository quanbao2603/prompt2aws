//! P6: User-pinned override application, bottom-up container expansion, and
//! deterministic monotonic sibling overlap resolution.
//!
//! Priority rule: pinned node > pinned container > auto-placed element.

use std::collections::BTreeMap;

use p2a_schema::{FlowDirection, ValidationIssue};

use crate::codes;
use crate::error::LayoutError;
use crate::geometry::{snap_up_to_grid, IntRect};
use crate::hierarchy::{Hierarchy, ScopeKey};
use crate::limits::{CancelGuard, LayoutLimits};
use crate::pipeline::pack::build_container_geometry;
use crate::result::{ContainerGeometry, NodeGeometry};
use crate::scene::{place_label_relative_to_body, Scene};

struct PinCtx<'a> {
    scene: &'a Scene,
    hierarchy: &'a Hierarchy,
    limits: &'a LayoutLimits,
    cancel: &'a CancelGuard<'a>,
}

pub fn apply_pins_and_resolve_conflicts(
    scene: &Scene,
    hierarchy: &Hierarchy,
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
    limits: &LayoutLimits,
    cancel: &CancelGuard<'_>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Result<usize, LayoutError> {
    let ctx = PinCtx {
        scene,
        hierarchy,
        limits,
        cancel,
    };

    // 6.1 Apply pinned containers top-down; translate unpinned descendants with them.
    apply_pinned_containers(&ctx, containers, nodes)?;

    // 6.2 Apply pinned nodes (absolute coordinates of body_rect; node > container).
    apply_pinned_nodes(&ctx, nodes)?;

    // 6.3 Bottom-up container expansion so every descendant stays strictly contained.
    expand_containers_bottom_up(&ctx, containers, nodes, diagnostics, true)?;

    // 6.4 Deterministic monotonic sibling push per scope (innermost to outermost, then root).
    let mut scopes: Vec<ScopeKey> = hierarchy
        .containers_post_order
        .iter()
        .map(|cid| Some(cid.clone()))
        .collect();
    scopes.push(None);

    let mut total_push_iters = 0usize;
    for scope in scopes {
        cancel.check()?;
        let Some(children) = hierarchy.children_by_scope.get(&scope) else {
            continue;
        };
        if children.len() < 2 {
            continue;
        }
        let pushed =
            resolve_scope_sibling_overlaps(&ctx, &scope, children, containers, nodes, diagnostics)?;
        total_push_iters += pushed;
        if pushed > 0 {
            expand_containers_bottom_up(&ctx, containers, nodes, diagnostics, false)?;
        }
        report_pinned_sibling_overlaps(children, containers, nodes, diagnostics);
    }

    Ok(total_push_iters)
}

fn apply_pinned_containers(
    ctx: &PinCtx<'_>,
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
) -> Result<(), LayoutError> {
    for cid in &ctx.hierarchy.containers_pre_order {
        ctx.cancel.check()?;
        let Some(sc) = ctx.scene.containers.get(cid) else {
            continue;
        };
        if !sc.ov.pinned {
            continue;
        }
        let (Some(px), Some(py)) = (sc.ov.x, sc.ov.y) else {
            continue;
        };
        let Some(cur_outer) = containers.get(cid).map(|cg| cg.outer_rect) else {
            continue;
        };
        let dx = px.saturating_sub(cur_outer.x);
        let dy = py.saturating_sub(cur_outer.y);
        if dx != 0 || dy != 0 {
            translate_subtree(cid, (dx, dy), true, ctx, containers, nodes)?;
        }
    }
    Ok(())
}

fn apply_pinned_nodes(
    ctx: &PinCtx<'_>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
) -> Result<(), LayoutError> {
    let bound = ctx.limits.coord_bound;
    for (nid, sn) in &ctx.scene.nodes {
        if !sn.ov.pinned {
            continue;
        }
        let (Some(px), Some(py)) = (sn.ov.x, sn.ov.y) else {
            continue;
        };
        if let Some(ng) = nodes.get_mut(nid) {
            ng.body_rect = IntRect::new_checked(px, py, ng.body_rect.w, ng.body_rect.h, bound)?;
            ng.label_rect = place_label_relative_to_body(sn, ng.body_rect);
            ng.pinned = true;
        }
    }
    Ok(())
}

fn report_pinned_sibling_overlaps(
    children: &[String],
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
    diagnostics: &mut Vec<ValidationIssue>,
) {
    for i in 0..children.len() {
        for j in (i + 1)..children.len() {
            let (a, b) = (&children[i], &children[j]);
            let ra = entity_bounds(a, containers, nodes);
            let rb = entity_bounds(b, containers, nodes);
            if !ra.intersects_strict(rb) {
                continue;
            }
            if is_pinned(a, containers, nodes) && is_pinned(b, containers, nodes) {
                diagnostics.push(ValidationIssue::warning(
                    codes::LAYOUT_PINNED_OVERLAP,
                    format!("layout_overrides.{a}"),
                    format!(
                        "pinned elements '{a}' and '{b}' overlap; both pinned positions preserved"
                    ),
                ));
            } else if let Some((node_id, container_id)) =
                pinned_node_over_unpinned_container(a, b, containers, nodes)
            {
                diagnostics.push(ValidationIssue::warning(
                    codes::LAYOUT_PINNED_OVERLAP,
                    format!("layout_overrides.nodes.{node_id}"),
                    format!(
                        "pinned node '{node_id}' overlaps unpinned container '{container_id}'; container position preserved"
                    ),
                ));
            }
        }
    }
}

fn pinned_node_over_unpinned_container<'a>(
    a: &'a str,
    b: &'a str,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> Option<(&'a str, &'a str)> {
    if nodes.get(a).is_some_and(|n| n.pinned) && containers.get(b).is_some_and(|c| !c.pinned) {
        Some((a, b))
    } else if nodes.get(b).is_some_and(|n| n.pinned) && containers.get(a).is_some_and(|c| !c.pinned)
    {
        Some((b, a))
    } else {
        None
    }
}

fn resolve_scope_sibling_overlaps(
    ctx: &PinCtx<'_>,
    scope: &ScopeKey,
    children: &[String],
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Result<usize, LayoutError> {
    let max_iters = ctx
        .limits
        .max_pin_push_multiplier
        .saturating_mul(children.len())
        .max(1);
    let min_gap = ctx.scene.grid.max(8);
    let mut scope_iters = 0usize;

    loop {
        ctx.cancel.check()?;
        if scope_iters >= max_iters {
            if find_first_unpinned_overlap(children, containers, nodes).is_some() {
                diagnostics.push(ValidationIssue::warning(
                    codes::LAYOUT_PIN_PUSH_LIMIT_REACHED,
                    scope_path(scope),
                    format!(
                        "sibling push reached cap ({max_iters} iterations) in scope '{}'",
                        scope.as_deref().unwrap_or("root")
                    ),
                ));
            }
            break;
        }

        let Some((blocker, victim)) = find_first_unpinned_overlap(children, containers, nodes)
        else {
            break;
        };

        let r_block = entity_bounds(&blocker, containers, nodes);
        let r_victim = entity_bounds(&victim, containers, nodes);
        let delta = compute_monotonic_push(
            r_block,
            r_victim,
            ctx.scene.direction,
            min_gap,
            ctx.scene.grid,
        );
        translate_subtree(&victim, delta, false, ctx, containers, nodes)?;
        scope_iters += 1;
    }

    Ok(scope_iters)
}

fn expand_containers_bottom_up(
    ctx: &PinCtx<'_>,
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
    diagnostics: &mut Vec<ValidationIssue>,
    report_pin_expansion: bool,
) -> Result<(), LayoutError> {
    let scene = ctx.scene;
    let bound = ctx.limits.coord_bound;
    let pad = scene.metrics.container_padding;
    for cid in &ctx.hierarchy.containers_post_order {
        let Some(sc) = scene.containers.get(cid) else {
            continue;
        };
        if sc.collapsed {
            continue;
        }
        let Some(children) = ctx.hierarchy.children_by_scope.get(&Some(cid.clone())) else {
            continue;
        };
        if children.is_empty() {
            continue;
        }

        let mut child_union: Option<IntRect> = None;
        for ch in children {
            let r = entity_bounds(ch, containers, nodes);
            if r.is_empty() {
                continue;
            }
            child_union = Some(match child_union {
                None => r,
                Some(acc) => acc.union_checked(r, bound)?,
            });
        }
        let Some(cu) = child_union else {
            continue;
        };

        let req_x = cu.x.saturating_sub(pad);
        let req_y = cu.y.saturating_sub(pad).saturating_sub(sc.header_h);
        let req_r = cu.right().saturating_add(pad);
        let req_b = cu.bottom().saturating_add(pad);
        let req_rect = IntRect::new_checked(
            req_x,
            req_y,
            req_r.saturating_sub(req_x).max(sc.header_min_w),
            req_b
                .saturating_sub(req_y)
                .max(scene.metrics.container_min_h),
            bound,
        )?;

        let Some(cur_outer) = containers.get(cid).map(|cg| cg.outer_rect) else {
            continue;
        };
        if !cur_outer.contains_rect(req_rect) {
            let expanded = cur_outer.union_checked(req_rect, bound)?;
            if sc.ov.pinned && report_pin_expansion {
                diagnostics.push(ValidationIssue::warning(
                    codes::LAYOUT_CONTAINER_PIN_EXPANDED,
                    format!("layout_overrides.containers.{cid}"),
                    format!(
                        "pinned container '{cid}' was expanded to enclose pinned descendant(s)"
                    ),
                ));
            }
            containers.insert(
                cid.clone(),
                build_container_geometry(sc, expanded, &scene.metrics),
            );
        }
    }
    Ok(())
}

fn translate_subtree(
    root_id: &str,
    delta: (i32, i32),
    move_root_even_if_pinned: bool,
    ctx: &PinCtx<'_>,
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
) -> Result<(), LayoutError> {
    let (dx, dy) = delta;
    let bound = ctx.limits.coord_bound;
    if let Some(sc) = ctx.scene.containers.get(root_id) {
        if !move_root_even_if_pinned && sc.ov.pinned {
            return Ok(());
        }
        if let Some(cg) = containers.get(root_id) {
            let moved = cg.outer_rect.translate_checked(dx, dy, bound)?;
            containers.insert(
                root_id.to_string(),
                build_container_geometry(sc, moved, &ctx.scene.metrics),
            );
        }
        if let Some(children) = ctx
            .hierarchy
            .children_by_scope
            .get(&Some(root_id.to_string()))
        {
            for ch in children {
                translate_subtree(ch, delta, false, ctx, containers, nodes)?;
            }
        }
    } else if let Some(sn) = ctx.scene.nodes.get(root_id) {
        if !move_root_even_if_pinned && sn.ov.pinned {
            return Ok(());
        }
        if let Some(ng) = nodes.get_mut(root_id) {
            ng.body_rect = ng.body_rect.translate_checked(dx, dy, bound)?;
            ng.label_rect = place_label_relative_to_body(sn, ng.body_rect);
        }
    }
    Ok(())
}

fn find_first_unpinned_overlap(
    children: &[String],
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> Option<(String, String)> {
    for i in 0..children.len() {
        for j in (i + 1)..children.len() {
            let (a, b) = (&children[i], &children[j]);
            let pa = is_pinned(a, containers, nodes);
            let pb = is_pinned(b, containers, nodes);
            if pa && pb {
                continue;
            }
            if !entity_bounds(a, containers, nodes)
                .intersects_strict(entity_bounds(b, containers, nodes))
            {
                continue;
            }
            // Guard: never shove an unpinned container because a single pinned sibling node
            // overlaps it (non-blocking warning emitted by `report_pinned_sibling_overlaps`).
            if pinned_node_over_unpinned_container(a, b, containers, nodes).is_some() {
                continue;
            }
            return if pb && !pa {
                Some((b.clone(), a.clone()))
            } else {
                Some((a.clone(), b.clone()))
            };
        }
    }
    None
}

fn compute_monotonic_push(
    blocker: IntRect,
    victim: IntRect,
    direction: FlowDirection,
    min_gap: i32,
    grid: i32,
) -> (i32, i32) {
    let dx = blocker
        .right()
        .saturating_add(min_gap)
        .saturating_sub(victim.x);
    let dy = blocker
        .bottom()
        .saturating_add(min_gap)
        .saturating_sub(victim.y);
    let push_x = snap_up_to_grid(dx.max(grid), grid);
    let push_y = snap_up_to_grid(dy.max(grid), grid);
    match direction {
        FlowDirection::Lr | FlowDirection::Rl => {
            if push_x <= push_y.saturating_mul(2) {
                (push_x, 0)
            } else {
                (0, push_y)
            }
        }
        FlowDirection::Tb | FlowDirection::Bt => {
            if push_y <= push_x.saturating_mul(2) {
                (0, push_y)
            } else {
                (push_x, 0)
            }
        }
    }
}

fn is_pinned(
    id: &str,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> bool {
    containers
        .get(id)
        .map(|c| c.pinned)
        .or_else(|| nodes.get(id).map(|n| n.pinned))
        .unwrap_or(false)
}

fn entity_bounds(
    id: &str,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> IntRect {
    containers
        .get(id)
        .map(|c| c.outer_rect)
        .or_else(|| nodes.get(id).map(NodeGeometry::total_bounds))
        .unwrap_or(IntRect::ZERO)
}

fn scope_path(scope: &ScopeKey) -> String {
    match scope {
        Some(cid) => format!("topology.containers.{cid}"),
        None => "topology".to_string(),
    }
}
