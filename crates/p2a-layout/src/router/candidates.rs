//! Shared-budget A* candidate side-pair fallback/detour refinement.

use std::collections::BTreeMap;

use p2a_schema::layout::PortSide;

use crate::error::LayoutError;
use crate::geometry::{simplify_orthogonal_polyline, IntPoint, IntRect, Segment};
use crate::ports::candidates::{effective_flow_direction, generate_candidate_side_pairs};
use crate::ports::{side_usable_span, ResolvedEdgePorts};
use crate::result::{ContainerGeometry, NodeGeometry, RouteOrigin};
use crate::scene::{Scene, SceneEdge};

use super::astar::{run_grid_astar, AStarRequest};
use super::obstacles::{snap_port_to_grid_stub, EdgeObstacleContext};
use super::occupancy::OccupancyGrid;
use super::orthogonalize::orthogonalize_waypoint_chain;
use super::{GridDir, GridSpec, RouteRequest};

pub(super) struct CandidateRouteOutcome {
    pub points: Vec<IntPoint>,
    pub origin: RouteOrigin,
    pub source_side: PortSide,
    pub target_side: PortSide,
    pub source_point: IntPoint,
    pub target_point: IntPoint,
    pub expanded: usize,
    pub cells: Option<Vec<(i32, i32)>>,
}

pub(super) struct AlternateSideRequest<'a> {
    pub se: &'a SceneEdge,
    pub ep: &'a ResolvedEdgePorts,
    pub req: &'a RouteRequest<'a>,
    pub grid: GridSpec,
    pub ctx: &'a EdgeObstacleContext,
    pub occ: &'a OccupancyGrid,
    pub active_ports: &'a BTreeMap<String, ResolvedEdgePorts>,
    pub primary_pts: &'a [IntPoint],
    pub primary_origin: RouteOrigin,
    pub remaining_budget: usize,
}

pub(super) fn try_alternate_side_pairs(
    alt_req: &AlternateSideRequest<'_>,
) -> Result<Option<CandidateRouteOutcome>, LayoutError> {
    let AlternateSideRequest {
        se,
        ep,
        req,
        grid,
        ctx,
        occ,
        active_ports,
        primary_pts,
        primary_origin,
        remaining_budget,
    } = *alt_req;
    if remaining_budget == 0
        || se.ov.source_port.is_some()
        || se.ov.target_port.is_some()
        || !se.ov.waypoints.is_empty()
    {
        return Ok(None);
    }

    let primary_is_fallback = matches!(primary_origin, RouteOrigin::FallbackOrthogonal);
    let primary_bends = primary_pts.len().saturating_sub(2);
    let primary_len = polyline_length(primary_pts);
    let manhattan = ep.source_point.manhattan_distance(ep.target_point);

    // Only spend remaining shared budget when primary route fell back or took an obvious detour.
    if !primary_is_fallback && !(primary_bends >= 4 && primary_len > manhattan + 64) {
        return Ok(None);
    }

    let src_rect = entity_rect(&se.effective_from, req.containers, req.nodes);
    let dst_rect = entity_rect(&se.effective_to, req.containers, req.nodes);
    let dir = effective_flow_direction(&se.id, req.scene, req.hierarchy);
    let candidates = generate_candidate_side_pairs(src_rect, dst_rect, dir, None, None);

    let mut budget = remaining_budget;
    let mut total_expanded = 0usize;
    let mut best: Option<(usize, i64, CandidateRouteOutcome)> = None;

    for (alt_src_side, alt_dst_side) in candidates
        .into_iter()
        .filter(|&pair| pair != (ep.source_side, ep.target_side))
        .take(3)
    {
        if budget == 0 {
            break;
        }
        req.cancel.check()?;
        let alt_src_pt = pick_face_point(
            &se.effective_from,
            alt_src_side,
            &se.id,
            req,
            active_ports,
            dst_rect.center(),
        );
        let alt_dst_pt = pick_face_point(
            &se.effective_to,
            alt_dst_side,
            &se.id,
            req,
            active_ports,
            src_rect.center(),
        );

        let (start_stub, start_cell) = snap_port_to_grid_stub(
            alt_src_pt,
            alt_src_side,
            grid,
            ctx,
            req.scene.metrics.clearance,
        );
        let (end_stub, goal_cell) = snap_port_to_grid_stub(
            alt_dst_pt,
            alt_dst_side,
            grid,
            ctx,
            req.scene.metrics.clearance,
        );

        let astar_res = run_grid_astar(&AStarRequest {
            start: start_cell,
            goal: goal_cell,
            start_dir: GridDir::from_port_side(alt_src_side),
            goal_entry_dir: GridDir::from_port_side(alt_dst_side).opposite(),
            grid,
            ctx,
            occ,
            use_soft_penalties: !primary_is_fallback,
            max_expansions: budget,
            cancel: req.cancel,
        })?;
        budget = budget.saturating_sub(astar_res.expanded);
        total_expanded = total_expanded.saturating_add(astar_res.expanded);

        if let Some(grid_cells) = astar_res.path {
            let mut full_pts = start_stub;
            for &(gx, gy) in &grid_cells {
                full_pts.push(grid.cell_point(gx, gy));
            }
            for pt in end_stub.into_iter().rev() {
                full_pts.push(pt);
            }
            let cleaned = simplify_orthogonal_polyline(orthogonalize_waypoint_chain(&full_pts));
            let bends = cleaned.len().saturating_sub(2);
            let len = polyline_length(&cleaned);

            let beats_primary = primary_is_fallback || (bends, len) < (primary_bends, primary_len);
            if beats_primary {
                let is_better = best
                    .as_ref()
                    .is_none_or(|(bb, bl, _)| (bends, len) < (*bb, *bl));
                if is_better {
                    best = Some((
                        bends,
                        len,
                        CandidateRouteOutcome {
                            points: cleaned,
                            origin: RouteOrigin::AutoOrthogonal,
                            source_side: alt_src_side,
                            target_side: alt_dst_side,
                            source_point: alt_src_pt,
                            target_point: alt_dst_pt,
                            expanded: total_expanded,
                            cells: Some(grid_cells),
                        },
                    ));
                }
            }
        }
    }

    Ok(best.map(|(_, _, mut outcome)| {
        outcome.expanded = total_expanded;
        outcome
    }))
}

fn polyline_length(pts: &[IntPoint]) -> i64 {
    pts.windows(2)
        .map(|w| Segment::new(w[0], w[1]).length())
        .sum()
}

fn entity_rect(
    id: &str,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> IntRect {
    containers
        .get(id)
        .map(|c| c.outer_rect)
        .or_else(|| nodes.get(id).map(|n| n.body_rect))
        .unwrap_or(IntRect::ZERO)
}

fn pick_face_point(
    entity_id: &str,
    side: PortSide,
    cur_edge_id: &str,
    req: &RouteRequest<'_>,
    active_ports: &BTreeMap<String, ResolvedEdgePorts>,
    other_center: IntPoint,
) -> IntPoint {
    let grid = req.scene.grid;
    let is_horizontal = matches!(side, PortSide::Top | PortSide::Bottom);
    let (fixed, start, end) = side_usable_span(entity_id, side, req.containers, req.nodes);
    let len = end.saturating_sub(start).max(0);
    let raw = start.saturating_add(len / 2);
    let mid = if len >= grid * 2 {
        crate::geometry::snap_to_grid(raw, grid).clamp(start, end)
    } else {
        raw.clamp(start, end)
    };

    let slot_gap = grid.min(6);
    let mut occupied: Vec<i32> = Vec::new();
    for (eid, ep) in active_ports {
        if eid == cur_edge_id {
            continue;
        }
        let Some(se) = req.scene.edges.get(eid) else {
            continue;
        };
        if se.effective_from == entity_id && ep.source_side == side {
            occupied.push(if is_horizontal {
                ep.source_point.x
            } else {
                ep.source_point.y
            });
        }
        if se.effective_to == entity_id && ep.target_side == side {
            occupied.push(if is_horizontal {
                ep.target_point.x
            } else {
                ep.target_point.y
            });
        }
    }

    let make_pt = |pos: i32| {
        if is_horizontal {
            IntPoint::new(pos, fixed)
        } else {
            IntPoint::new(fixed, pos)
        }
    };
    let slot_free = |pos: i32| !occupied.iter().any(|&o| (o - pos).abs() < slot_gap);

    let mut along = mid;
    if len >= grid && !slot_free(along) {
        let other_along = if is_horizontal {
            other_center.x
        } else {
            other_center.y
        };
        let prefer_plus = other_along >= mid;
        let step = grid.max(4);
        let max_steps = (len / step).clamp(1, 16);
        for d in 1..=max_steps {
            let first = if prefer_plus {
                mid.saturating_add(step * d)
            } else {
                mid.saturating_sub(step * d)
            };
            if first >= start && first <= end && slot_free(first) {
                along = first;
                break;
            }
            let second = if prefer_plus {
                mid.saturating_sub(step * d)
            } else {
                mid.saturating_add(step * d)
            };
            if second >= start && second <= end && slot_free(second) {
                along = second;
                break;
            }
        }
    }
    make_pt(along)
}

pub(super) fn compute_routing_canvas(req: &RouteRequest<'_>) -> Result<IntRect, LayoutError> {
    let margin = (req.scene.grid * 6).max(48);
    let mut canvas_opt: Option<IntRect> = None;
    for c in req.containers.values() {
        canvas_opt = Some(match canvas_opt {
            None => c.outer_rect,
            Some(acc) => acc.union_checked(c.outer_rect, req.limits.coord_bound)?,
        });
    }
    for n in req.nodes.values() {
        let tb = n.total_bounds();
        canvas_opt = Some(match canvas_opt {
            None => tb,
            Some(acc) => acc.union_checked(tb, req.limits.coord_bound)?,
        });
    }
    for a in req.annotations.values() {
        if !a.rect.is_empty() {
            canvas_opt = Some(match canvas_opt {
                None => a.rect,
                Some(acc) => acc.union_checked(a.rect, req.limits.coord_bound)?,
            });
        }
    }
    canvas_opt
        .unwrap_or_else(|| IntRect::new(0, 0, 200, 200))
        .inflate_checked(margin, margin, req.limits.coord_bound)
}

pub(super) fn choose_adaptive_grid(canvas: IntRect, base_grid: i32, max_cells: usize) -> GridSpec {
    let mut step = base_grid.max(4);
    for _ in 0..8 {
        let ox = canvas.x.div_euclid(step) * step;
        let oy = canvas.y.div_euclid(step) * step;
        let gw = ((canvas.right() - ox) / step) + 2;
        let gh = ((canvas.bottom() - oy) / step) + 2;
        let cells = (gw.max(1) as usize).saturating_mul(gh.max(1) as usize);
        if cells <= max_cells {
            return GridSpec {
                step,
                ox,
                oy,
                w: gw.max(2),
                h: gh.max(2),
            };
        }
        step = step.saturating_mul(2);
    }
    let ox = canvas.x.div_euclid(step) * step;
    let oy = canvas.y.div_euclid(step) * step;
    let gw = (((canvas.right() - ox) / step) + 2).max(2);
    let gh = (((canvas.bottom() - oy) / step) + 2).max(2);
    GridSpec {
        step,
        ox,
        oy,
        w: gw,
        h: gh,
    }
}

pub(super) fn order_edges_by_span(
    scene: &Scene,
    ports: &BTreeMap<String, ResolvedEdgePorts>,
) -> Vec<String> {
    let mut ordered_edge_ids: Vec<String> = scene.edges.keys().cloned().collect();
    ordered_edge_ids.sort_by(|a, b| {
        let da = ports
            .get(a)
            .map(|p| p.source_point.manhattan_distance(p.target_point))
            .unwrap_or(0);
        let db = ports
            .get(b)
            .map(|p| p.source_point.manhattan_distance(p.target_point))
            .unwrap_or(0);
        da.cmp(&db).then_with(|| a.cmp(b))
    });
    ordered_edge_ids
}
