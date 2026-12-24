//! Direct 0-bend straight orthogonal route fast-path, outward port stub snapping, and grid cell recording.

use std::collections::BTreeMap;

use p2a_schema::layout::PortSide;

use crate::geometry::{IntPoint, Segment};
use crate::ports::ResolvedEdgePorts;
use crate::result::EdgeRoute;

use super::obstacles::EdgeObstacleContext;
use super::{GridDir, GridSpec};

/// Attempts a clean 0-bend straight orthogonal route between collinear forward opposite ports.
pub(super) fn try_direct_straight_route(
    edge_id: &str,
    ep: &ResolvedEdgePorts,
    ctx: &EdgeObstacleContext,
    existing_edges: &BTreeMap<String, EdgeRoute>,
) -> Option<Vec<IntPoint>> {
    let (src, dst) = (ep.source_point, ep.target_point);
    let aligned = match (ep.source_side, ep.target_side) {
        (PortSide::Right, PortSide::Left) => src.x < dst.x && src.y == dst.y,
        (PortSide::Left, PortSide::Right) => src.x > dst.x && src.y == dst.y,
        (PortSide::Bottom, PortSide::Top) => src.y < dst.y && src.x == dst.x,
        (PortSide::Top, PortSide::Bottom) => src.y > dst.y && src.x == dst.x,
        _ => false,
    };
    if !aligned {
        return None;
    }
    let seg = Segment::new(src, dst);
    if ctx.segment_hits_hard(src, dst) || ctx.segment_rejected_by_soft_obstacles(seg) {
        return None;
    }
    for (oid, other) in existing_edges {
        if oid != edge_id
            && other
                .points
                .windows(2)
                .any(|w| seg.collinear_overlaps(Segment::new(w[0], w[1])))
        {
            return None;
        }
    }
    Some(vec![src, dst])
}

/// Computes the desired outward stub push (up to 24px) before snapping to the adaptive grid,
/// capped so opposite-face endpoints never overshoot each other in tight gaps.
pub(super) fn preferred_stub_push(
    port: IntPoint,
    other_port: IntPoint,
    side: PortSide,
    other_side: PortSide,
    min_push: i32,
) -> i32 {
    let target = 24.max(min_push);
    if side == other_side {
        return target;
    }
    let opposite = match (side, other_side) {
        (PortSide::Right, PortSide::Left) | (PortSide::Left, PortSide::Right) => {
            Some((other_port.x - port.x).abs())
        }
        (PortSide::Bottom, PortSide::Top) | (PortSide::Top, PortSide::Bottom) => {
            Some((other_port.y - port.y).abs())
        }
        _ => None,
    };
    if let Some(gap) = opposite {
        return (gap / 3).max(min_push).min(target);
    }
    let (dx, dy) = GridDir::from_port_side(side).delta();
    let axis_delta = (other_port.x - port.x) * dx + (other_port.y - port.y) * dy;
    if axis_delta > 0 {
        (axis_delta / 2).max(min_push).min(target)
    } else {
        target
    }
}

/// Snaps an outward port to the first unobstructed grid cell along its face normal,
/// preferring a generous 24px stub when clear and falling back to 16px / `min_push`
/// when constrained by headers, container borders, or nearby obstacles.
pub(crate) fn snap_port_to_grid_stub(
    port: IntPoint,
    side: PortSide,
    grid: GridSpec,
    ctx: &EdgeObstacleContext,
    clearance: i32,
    preferred_push: i32,
) -> (Vec<IntPoint>, (i32, i32)) {
    let (dx, dy) = GridDir::from_port_side(side).delta();
    let min_push = clearance.max(grid.step);
    let max_push = preferred_push.max(min_push);
    let round_out = |p: i32, o: i32, d: i32| match d {
        1 => (p - o + grid.step - 1).div_euclid(grid.step),
        -1 => (p - o).div_euclid(grid.step),
        _ => (p - o + grid.step / 2).div_euclid(grid.step),
    };

    let mut pushes: Vec<i32> = Vec::with_capacity(3);
    for p in [max_push, 16, min_push] {
        if p >= min_push && p <= max_push && !pushes.contains(&p) {
            pushes.push(p);
        }
    }
    for &push in &pushes {
        let probe_x = port.x.saturating_add(dx * push);
        let probe_y = port.y.saturating_add(dy * push);
        let gx = round_out(probe_x, grid.ox, dx).clamp(0, grid.w - 1);
        let gy = round_out(probe_y, grid.oy, dy).clamp(0, grid.h - 1);
        let gp = grid.cell_point(gx, gy);
        let mid = match side {
            PortSide::Left | PortSide::Right => IntPoint::new(gp.x, port.y),
            PortSide::Top | PortSide::Bottom => IntPoint::new(port.x, gp.y),
        };
        if ctx.point_inside_hard(gp)
            || ctx.segment_hits_hard(port, mid)
            || ctx.segment_hits_hard(mid, gp)
        {
            continue;
        }
        let stub_seg = Segment::new(port, gp);
        if push > min_push && !is_clean_outward_stub(port, mid, gp, stub_seg, ctx) {
            continue;
        }
        let mut stub = vec![port];
        if mid != port && mid != gp {
            stub.push(mid);
        }
        return (stub, (gx, gy));
    }

    // Fallback search along outward ray with minimum clearance.
    for mult in 1..=6 {
        let probe_x = port.x.saturating_add(dx * min_push * mult);
        let probe_y = port.y.saturating_add(dy * min_push * mult);
        let gx = round_out(probe_x, grid.ox, dx).clamp(0, grid.w - 1);
        let gy = round_out(probe_y, grid.oy, dy).clamp(0, grid.h - 1);
        let gp = grid.cell_point(gx, gy);
        if ctx.point_inside_hard(gp) {
            continue;
        }
        let mid = match side {
            PortSide::Left | PortSide::Right => IntPoint::new(gp.x, port.y),
            PortSide::Top | PortSide::Bottom => IntPoint::new(port.x, gp.y),
        };
        if !ctx.segment_hits_hard(port, mid) && !ctx.segment_hits_hard(mid, gp) {
            let mut stub = vec![port];
            if mid != port && mid != gp {
                stub.push(mid);
            }
            return (stub, (gx, gy));
        }
    }

    let probe_x = port.x.saturating_add(dx * min_push);
    let probe_y = port.y.saturating_add(dy * min_push);
    let gx = ((probe_x - grid.ox + grid.step / 2) / grid.step).clamp(0, grid.w - 1);
    let gy = ((probe_y - grid.oy + grid.step / 2) / grid.step).clamp(0, grid.h - 1);
    (vec![port], (gx, gy))
}

fn is_clean_outward_stub(
    port: IntPoint,
    mid: IntPoint,
    gp: IntPoint,
    seg: Segment,
    ctx: &EdgeObstacleContext,
) -> bool {
    ctx.is_clean_outward_stub_geometry(port, mid, gp, seg)
}

/// Records approximate grid cells along a straight orthogonal segment into `cells`.
pub(super) fn straight_segment_grid_cells(
    a: IntPoint,
    b: IntPoint,
    grid: GridSpec,
) -> Vec<(i32, i32)> {
    let cell_idx = |v: i32, origin: i32, limit: i32| {
        ((v - origin + grid.step / 2).div_euclid(grid.step)).clamp(0, (limit - 1).max(0))
    };
    let (gx0, gy0) = (
        cell_idx(a.x, grid.ox, grid.w),
        cell_idx(a.y, grid.oy, grid.h),
    );
    let (gx1, gy1) = (
        cell_idx(b.x, grid.ox, grid.w),
        cell_idx(b.y, grid.oy, grid.h),
    );
    let mut out = Vec::new();
    if gy0 == gy1 {
        for gx in gx0.min(gx1)..=gx0.max(gx1) {
            out.push((gx, gy0));
        }
    } else if gx0 == gx1 {
        for gy in gy0.min(gy1)..=gy0.max(gy1) {
            out.push((gx0, gy));
        }
    }
    out
}
