//! P8.3 post-nudging orthogonal stub refinement and route quality guardrails.
//!
//! Centers Z-bends and pulls cramped boundary bends away from node borders to guarantee
//! clean perpendicular lead-in/lead-out stubs (`>= TARGET_MIN_STUB` when space allows)
//! without changing endpoints or regressing length, bends, crossings, collinear overlaps,
//! or obstacle hits.

use std::collections::BTreeMap;

use p2a_schema::layout::PortSide;

use crate::error::LayoutError;
use crate::geometry::{IntPoint, IntRect, Segment};
use crate::hierarchy::EdgeHierarchyKind;
use crate::limits::CancelGuard;
use crate::ports::candidates::effective_flow_direction;
use crate::result::{EdgeRoute, RouteOrigin};

use super::obstacles::EdgeObstacleContext;
use super::refine_geom::{try_refine_end, try_refine_u_route, try_refine_z_route, TARGET_MIN_STUB};
use super::RouteRequest;

const MAX_U_EXTRA_LEN: i64 = 80;

/// Post-nudging deterministic refinement pass that ensures clean perpendicular stubs
/// (`>= TARGET_MIN_STUB` when corridor space allows) without regressing any quality metric.
pub fn refine_orthogonal_routes(
    req: &RouteRequest<'_>,
    edges: &mut BTreeMap<String, EdgeRoute>,
    cancel: &CancelGuard<'_>,
) -> Result<(), LayoutError> {
    let edge_ids: Vec<String> = edges.keys().cloned().collect();
    let mut edge_bboxes: BTreeMap<String, Option<IntRect>> = edges
        .iter()
        .map(|(id, e)| (id.clone(), polyline_bbox(&e.points)))
        .collect();
    let grid = req.scene.grid.max(4);

    for (idx, edge_id) in edge_ids.iter().enumerate() {
        if idx.is_multiple_of(64) {
            cancel.check()?;
        }
        let Some(edge) = edges.get(edge_id) else {
            continue;
        };
        if matches!(
            edge.origin,
            RouteOrigin::AutoStraight | RouteOrigin::PinnedWaypoints
        ) || edge.points.len() < 4
        {
            continue;
        }
        if req.hierarchy.edge_info.get(edge_id).is_some_and(|i| {
            matches!(
                i.kind,
                EdgeHierarchyKind::SelfLoop | EdgeHierarchyKind::AncestorDescendant
            )
        }) {
            continue;
        }
        let n = edge.points.len();
        let first_len = seg_len(edge.points[0], edge.points[1]);
        let last_len = seg_len(edge.points[n - 2], edge.points[n - 1]);
        if first_len >= TARGET_MIN_STUB && last_len >= TARGET_MIN_STUB {
            continue;
        }
        let Some(se) = req.scene.edges.get(edge_id) else {
            continue;
        };
        let (src_side, dst_side) = (edge.source_side, edge.target_side);

        let direction = effective_flow_direction(edge_id, req.scene, req.hierarchy);
        let ctx = EdgeObstacleContext::build(
            se,
            req.hierarchy,
            req.containers,
            req.nodes,
            req.annotations,
            req.scene.metrics.clearance,
            direction,
        );
        let env = RefineAuditEnv {
            self_id: edge_id,
            ctx: &ctx,
            edges,
            edge_bboxes: &edge_bboxes,
            src_side,
            dst_side,
        };
        let mut cur_pts = edge.points.clone();
        let mut cur_stats = audit_route(&cur_pts, &env);
        let mut changed = false;

        if cur_pts.len() == 4 {
            if let Some(cand) =
                try_refine_z_route(&cur_pts, se.label_size.w, se.label_size.h, grid, |c| {
                    is_valid_refined_route(c, &cur_pts, &cur_stats, &env, 0)
                })
            {
                cur_pts = cand;
                changed = true;
            } else if let Some(cand) = try_refine_u_route(&cur_pts, grid, |c| {
                is_valid_refined_route(c, &cur_pts, &cur_stats, &env, MAX_U_EXTRA_LEN)
            }) {
                cur_pts = cand;
                changed = true;
            }
        } else {
            if last_len < TARGET_MIN_STUB {
                if let Some(cand) = try_refine_end(&cur_pts, true, grid, |c| {
                    is_valid_refined_route(c, &cur_pts, &cur_stats, &env, MAX_U_EXTRA_LEN)
                }) {
                    cur_stats = audit_route(&cand, &env);
                    cur_pts = cand;
                    changed = true;
                }
            }
            let cur_first = seg_len(cur_pts[0], cur_pts[1]);
            if cur_first < TARGET_MIN_STUB {
                if let Some(cand) = try_refine_end(&cur_pts, false, grid, |c| {
                    is_valid_refined_route(c, &cur_pts, &cur_stats, &env, MAX_U_EXTRA_LEN)
                }) {
                    cur_pts = cand;
                    changed = true;
                }
            }
        }

        if changed {
            edge_bboxes.insert(edge_id.clone(), polyline_bbox(&cur_pts));
            if let Some(slot) = edges.get_mut(edge_id) {
                slot.points = cur_pts;
            }
        }
    }
    Ok(())
}

fn seg_len(a: IntPoint, b: IntPoint) -> i32 {
    (a.x - b.x).abs().saturating_add((a.y - b.y).abs())
}

fn polyline_bbox(points: &[IntPoint]) -> Option<IntRect> {
    let first = *points.first()?;
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (first.x, first.x, first.y, first.y);
    for p in &points[1..] {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    Some(IntRect::new(
        min_x,
        min_y,
        max_x.saturating_sub(min_x),
        max_y.saturating_sub(min_y),
    ))
}

#[derive(Clone, Copy)]
struct RouteAuditStats {
    first: IntPoint,
    last: IntPoint,
    length: i64,
    bends: usize,
    hard_hits: usize,
    header_hits: usize,
    border_along_hits: usize,
    border_cross_hits: usize,
    unrelated_hits: usize,
    collinear_overlaps: usize,
    edge_crossings: usize,
}

struct RefineAuditEnv<'a> {
    self_id: &'a str,
    ctx: &'a EdgeObstacleContext,
    edges: &'a BTreeMap<String, EdgeRoute>,
    edge_bboxes: &'a BTreeMap<String, Option<IntRect>>,
    src_side: PortSide,
    dst_side: PortSide,
}

fn audit_route(pts: &[IntPoint], env: &RefineAuditEnv<'_>) -> RouteAuditStats {
    let RefineAuditEnv {
        self_id,
        ctx,
        edges,
        edge_bboxes,
        ..
    } = *env;
    let first = pts.first().copied().unwrap_or(IntPoint::ZERO);
    let last = pts.last().copied().unwrap_or(IntPoint::ZERO);
    let bb = polyline_bbox(pts);
    let mut stats = RouteAuditStats {
        first,
        last,
        length: 0,
        bends: pts.len().saturating_sub(2),
        hard_hits: 0,
        header_hits: 0,
        border_along_hits: 0,
        border_cross_hits: 0,
        unrelated_hits: 0,
        collinear_overlaps: 0,
        edge_crossings: 0,
    };
    for w in pts.windows(2) {
        let seg = Segment::new(w[0], w[1]);
        stats.length = stats.length.saturating_add(seg.length());
        if ctx.segment_hits_hard(w[0], w[1]) {
            stats.hard_hits += 1;
        }
        if ctx.audit_segment_headers(seg) {
            stats.header_hits += 1;
        }
        let (along, cross) = ctx.audit_segment_container_borders(seg);
        stats.border_along_hits += along;
        stats.border_cross_hits += cross;
        if ctx.intersects_any_unrelated_container(seg) {
            stats.unrelated_hits += 1;
        }
        for (oid, oe) in edges {
            if oid == self_id || matches!(oe.origin, RouteOrigin::AutoStraight) {
                continue;
            }
            let overlap = match (bb, edge_bboxes.get(oid).copied().flatten()) {
                (Some(a), Some(b)) => a.intersects_inclusive(b),
                _ => true,
            };
            if !overlap {
                continue;
            }
            for wb in oe.points.windows(2) {
                let sb = Segment::new(wb[0], wb[1]);
                if seg.collinear_overlaps(sb) {
                    stats.collinear_overlaps += 1;
                }
                if seg.orthogonal_crosses(sb) {
                    stats.edge_crossings += 1;
                }
            }
        }
    }
    stats
}

fn is_valid_refined_route(
    cand: &[IntPoint],
    orig_pts: &[IntPoint],
    orig: &RouteAuditStats,
    env: &RefineAuditEnv<'_>,
    max_extra_len: i64,
) -> bool {
    if cand.len() < 2
        || cand.first().copied() != Some(orig.first)
        || cand.last().copied() != Some(orig.last)
        || cand
            .windows(2)
            .any(|w| w[0] == w[1] || !Segment::new(w[0], w[1]).is_orthogonal())
    {
        return false;
    }
    if orig_pts.len() >= 2 {
        if segment_matches_port_exit(orig_pts[0], orig_pts[1], env.src_side)
            && !segment_matches_port_exit(cand[0], cand[1], env.src_side)
        {
            return false;
        }
        let on = orig_pts.len() - 2;
        let cn = cand.len() - 2;
        if segment_matches_port_entry(orig_pts[on], orig_pts[on + 1], env.dst_side)
            && !segment_matches_port_entry(cand[cn], cand[cn + 1], env.dst_side)
        {
            return false;
        }
    }
    let stats = audit_route(cand, env);
    if stats.length > orig.length.saturating_add(max_extra_len)
        || stats.bends > orig.bends
        || stats.hard_hits > 0
        || stats.header_hits > orig.header_hits
        || stats.border_along_hits > orig.border_along_hits
        || stats.border_cross_hits > orig.border_cross_hits
        || stats.unrelated_hits > orig.unrelated_hits
        || stats.edge_crossings > orig.edge_crossings
    {
        return false;
    }
    if orig.collinear_overlaps == 0 {
        stats.collinear_overlaps == 0
    } else {
        stats.collinear_overlaps <= orig.collinear_overlaps
    }
}

fn segment_matches_port_exit(a: IntPoint, b: IntPoint, side: PortSide) -> bool {
    match side {
        PortSide::Right => b.x > a.x && b.y == a.y,
        PortSide::Left => b.x < a.x && b.y == a.y,
        PortSide::Bottom => b.y > a.y && b.x == a.x,
        PortSide::Top => b.y < a.y && b.x == a.x,
    }
}

fn segment_matches_port_entry(a: IntPoint, b: IntPoint, side: PortSide) -> bool {
    match side {
        PortSide::Right => b.x < a.x && b.y == a.y,
        PortSide::Left => b.x > a.x && b.y == a.y,
        PortSide::Bottom => b.y < a.y && b.x == a.x,
        PortSide::Top => b.y > a.y && b.x == a.x,
    }
}
