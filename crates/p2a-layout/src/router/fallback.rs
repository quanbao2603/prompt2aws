//! Self-loop and controlled L/Z/perimeter fallback orthogonal route builders.

use std::collections::BTreeMap;

use p2a_schema::layout::PortSide;

use crate::geometry::{simplify_orthogonal_polyline, IntPoint, IntRect};
use crate::result::{ContainerGeometry, NodeGeometry};

use super::obstacles::EdgeObstacleContext;
use super::orthogonalize::orthogonalize_waypoint_chain;
use super::GridDir;

pub(super) fn build_self_loop(
    entity_id: &str,
    src: IntPoint,
    dst: IntPoint,
    offset: i32,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> Vec<IntPoint> {
    let bounds = if let Some(c) = containers.get(entity_id) {
        c.outer_rect
    } else if let Some(n) = nodes.get(entity_id) {
        n.body_rect
    } else {
        IntRect::new(src.x, src.y, 64, 64)
    };
    let top_y = bounds.y.saturating_sub(offset);
    let right_x = bounds.right().saturating_add(offset);
    simplify_orthogonal_polyline(vec![
        src,
        IntPoint::new(src.x, top_y),
        IntPoint::new(right_x, top_y),
        IntPoint::new(right_x, dst.y),
        dst,
    ])
}

pub(super) fn build_controlled_fallback_route(
    src: (IntPoint, PortSide),
    dst: (IntPoint, PortSide),
    clearance: i32,
    ctx: &EdgeObstacleContext,
    canvas: IntRect,
) -> Vec<IntPoint> {
    let (src_pt, src_side) = src;
    let (dst_pt, dst_side) = dst;
    let (sdx, sdy) = GridDir::from_port_side(src_side).delta();
    let (ddx, ddy) = GridDir::from_port_side(dst_side).delta();
    let pad = clearance.max(16);
    let p1 = IntPoint::new(src_pt.x + sdx * pad, src_pt.y + sdy * pad);
    let p2 = IntPoint::new(dst_pt.x + ddx * pad, dst_pt.y + ddy * pad);

    // Try L-bend, Z-bend, and outer-perimeter detour candidates; pick first obstacle-free one.
    let mid_x = (p1.x + p2.x) / 2;
    let mid_y = (p1.y + p2.y) / 2;
    let candidates = [
        vec![
            src_pt,
            p1,
            IntPoint::new(mid_x, p1.y),
            IntPoint::new(mid_x, p2.y),
            p2,
            dst_pt,
        ],
        vec![
            src_pt,
            p1,
            IntPoint::new(p1.x, mid_y),
            IntPoint::new(p2.x, mid_y),
            p2,
            dst_pt,
        ],
        vec![
            src_pt,
            p1,
            IntPoint::new(p1.x, canvas.y),
            IntPoint::new(p2.x, canvas.y),
            p2,
            dst_pt,
        ],
        vec![
            src_pt,
            p1,
            IntPoint::new(p1.x, canvas.bottom()),
            IntPoint::new(p2.x, canvas.bottom()),
            p2,
            dst_pt,
        ],
    ];

    for cand in &candidates {
        let ortho = simplify_orthogonal_polyline(orthogonalize_waypoint_chain(cand));
        let clean = ortho.windows(2).all(|w| !ctx.segment_hits_hard(w[0], w[1]));
        if clean {
            return ortho;
        }
    }
    simplify_orthogonal_polyline(orthogonalize_waypoint_chain(&candidates[0]))
}
