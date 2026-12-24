//! Corridor obstacle index and outward stub feasibility scoring for candidate port pairs.

use std::collections::BTreeMap;

use p2a_schema::layout::PortSide;

use crate::geometry::{IntPoint, IntRect, Segment};
use crate::result::{AnnotationGeometry, ContainerGeometry, NodeGeometry};

use super::side_usable_span;

const BUCKET_SIZE: i32 = 128;

/// Direction unit vector pointing outward from a `PortSide`.
pub(crate) const fn side_delta(side: PortSide) -> (i32, i32) {
    match side {
        PortSide::Right => (1, 0),
        PortSide::Left => (-1, 0),
        PortSide::Bottom => (0, 1),
        PortSide::Top => (0, -1),
    }
}

/// Precomputed spatial obstacle index built once per page for fast port selection.
pub(crate) struct CorridorObstacleIndex {
    pub static_hard: Vec<IntRect>,
    pub hard_cells: BTreeMap<(i32, i32), Vec<usize>>,
    pub header_rects: Vec<IntRect>,
    pub header_cells: BTreeMap<(i32, i32), Vec<usize>>,
}

impl CorridorObstacleIndex {
    pub(crate) fn build(
        containers: &BTreeMap<String, ContainerGeometry>,
        nodes: &BTreeMap<String, NodeGeometry>,
        annotations: &BTreeMap<String, AnnotationGeometry>,
    ) -> Self {
        let mut static_hard = Vec::new();
        let mut hard_cells: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
        for n in nodes.values() {
            push_bucket(&mut static_hard, &mut hard_cells, n.body_rect);
            if !n.label_rect.is_empty() {
                push_bucket(&mut static_hard, &mut hard_cells, n.label_rect);
            }
        }
        for a in annotations.values() {
            if !a.rect.is_empty() {
                push_bucket(&mut static_hard, &mut hard_cells, a.rect);
            }
        }
        let mut header_rects = Vec::new();
        let mut header_cells: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
        for c in containers.values() {
            push_bucket(&mut header_rects, &mut header_cells, c.header_rect);
        }
        Self {
            static_hard,
            hard_cells,
            header_rects,
            header_cells,
        }
    }

    pub(crate) fn point_inside_hard(&self, p: IntPoint, extra_hard: &[IntRect]) -> bool {
        if extra_hard.iter().any(|r| r.contains_point_strict(p)) {
            return true;
        }
        let bx = p.x.div_euclid(BUCKET_SIZE);
        let by = p.y.div_euclid(BUCKET_SIZE);
        self.hard_cells.get(&(bx, by)).is_some_and(|list| {
            list.iter()
                .any(|&i| self.static_hard[i].contains_point_strict(p))
        })
    }

    pub(crate) fn seg_hits_hard(&self, seg: Segment, extra_hard: &[IntRect]) -> bool {
        if extra_hard
            .iter()
            .any(|r| seg.orthogonal_intersects_rect_interior(*r))
        {
            return true;
        }
        seg_hits_bucketed(seg, &self.static_hard, &self.hard_cells)
    }

    pub(crate) fn seg_hits_header(&self, seg: Segment) -> bool {
        seg_hits_bucketed(seg, &self.header_rects, &self.header_cells)
    }
}

fn push_bucket(rects: &mut Vec<IntRect>, cells: &mut BTreeMap<(i32, i32), Vec<usize>>, r: IntRect) {
    if r.is_empty() {
        return;
    }
    let idx = rects.len();
    rects.push(r);
    let bx0 = r.x.div_euclid(BUCKET_SIZE);
    let bx1 = r.right().div_euclid(BUCKET_SIZE);
    let by0 = r.y.div_euclid(BUCKET_SIZE);
    let by1 = r.bottom().div_euclid(BUCKET_SIZE);
    for bx in bx0..=bx1 {
        for by in by0..=by1 {
            cells.entry((bx, by)).or_default().push(idx);
        }
    }
}

fn seg_hits_bucketed(
    seg: Segment,
    rects: &[IntRect],
    cells: &BTreeMap<(i32, i32), Vec<usize>>,
) -> bool {
    let bx0 = seg.a.x.min(seg.b.x).div_euclid(BUCKET_SIZE);
    let bx1 = seg.a.x.max(seg.b.x).div_euclid(BUCKET_SIZE);
    let by0 = seg.a.y.min(seg.b.y).div_euclid(BUCKET_SIZE);
    let by1 = seg.a.y.max(seg.b.y).div_euclid(BUCKET_SIZE);
    for bx in bx0..=bx1 {
        for by in by0..=by1 {
            if let Some(list) = cells.get(&(bx, by)) {
                if list
                    .iter()
                    .any(|&i| seg.orthogonal_intersects_rect_interior(rects[i]))
                {
                    return true;
                }
            }
        }
    }
    false
}

pub(crate) fn has_clear_outward_stub(
    port: IntPoint,
    side: PortSide,
    index: &CorridorObstacleIndex,
    extra_hard: &[IntRect],
    step: i32,
) -> bool {
    let (dx, dy) = side_delta(side);
    for mult in 1..=4 {
        let probe = IntPoint::new(
            port.x
                .saturating_add(dx.saturating_mul(step).saturating_mul(mult)),
            port.y
                .saturating_add(dy.saturating_mul(step).saturating_mul(mult)),
        );
        if index.point_inside_hard(probe, extra_hard) {
            continue;
        }
        let seg = Segment::new(port, probe);
        if !index.seg_hits_hard(seg, extra_hard) {
            return true;
        }
    }
    false
}

pub(crate) struct FacePointQuery<'a> {
    pub entity_id: &'a str,
    pub side: PortSide,
    pub pinned_permille: Option<u16>,
    pub containers: &'a BTreeMap<String, ContainerGeometry>,
    pub nodes: &'a BTreeMap<String, NodeGeometry>,
    pub index: &'a CorridorObstacleIndex,
    pub extra_hard: &'a [IntRect],
    pub clearance: i32,
    pub grid: i32,
}

pub(crate) fn best_face_point_with_stub(query: &FacePointQuery<'_>) -> (IntPoint, bool) {
    let FacePointQuery {
        entity_id,
        side,
        pinned_permille,
        containers,
        nodes,
        index,
        extra_hard,
        clearance,
        grid,
    } = *query;
    let (fixed_coord, start, end) = side_usable_span(entity_id, side, containers, nodes);
    let len = end.saturating_sub(start).max(0);
    let permille = i64::from(pinned_permille.unwrap_or(500));
    let base_along =
        start.saturating_add(i32::try_from((i64::from(len) * permille) / 1000).unwrap_or(0));
    let make_pt = |along: i32| match side {
        PortSide::Top | PortSide::Bottom => IntPoint::new(along, fixed_coord),
        PortSide::Left | PortSide::Right => IntPoint::new(fixed_coord, along),
    };
    let base_pt = make_pt(base_along);
    if has_clear_outward_stub(base_pt, side, index, extra_hard, clearance) {
        return (base_pt, true);
    }
    if pinned_permille.is_some() {
        return (base_pt, false);
    }
    let step = grid.max(4);
    let max_steps = (len / step).clamp(1, 8);
    for d in 1..=max_steps {
        let off = d * step;
        if base_along + off <= end {
            let p = make_pt(base_along + off);
            if has_clear_outward_stub(p, side, index, extra_hard, clearance) {
                return (p, true);
            }
        }
        if base_along - off >= start {
            let p = make_pt(base_along - off);
            if has_clear_outward_stub(p, side, index, extra_hard, clearance) {
                return (p, true);
            }
        }
    }
    (base_pt, false)
}

pub(crate) struct CorridorEvalQuery<'a> {
    pub src_pt: IntPoint,
    pub src_side: PortSide,
    pub dst_pt: IntPoint,
    pub dst_side: PortSide,
    pub pad: i32,
    pub index: &'a CorridorObstacleIndex,
    pub extra_hard: &'a [IntRect],
}

pub(crate) fn evaluate_corridor(query: &CorridorEvalQuery<'_>) -> (u32, u32, u32, u32, i64) {
    let CorridorEvalQuery {
        src_pt,
        src_side,
        dst_pt,
        dst_side,
        pad,
        index,
        extra_hard,
    } = *query;
    let (sdx, sdy) = side_delta(src_side);
    let (ddx, ddy) = side_delta(dst_side);
    let p1 = IntPoint::new(
        src_pt.x.saturating_add(sdx * pad),
        src_pt.y.saturating_add(sdy * pad),
    );
    let p2 = IntPoint::new(
        dst_pt.x.saturating_add(ddx * pad),
        dst_pt.y.saturating_add(ddy * pad),
    );

    let dx = p2.x - p1.x;
    let dy = p2.y - p1.y;
    let src_away = dx * sdx + dy * sdy < 0;
    let dst_away = (-dx) * ddx + (-dy) * ddy < 0;
    let u_turn_count = if src_side == dst_side {
        0
    } else {
        u32::from(src_away) + u32::from(dst_away)
    };

    let mid_x = (p1.x + p2.x) / 2;
    let mid_y = (p1.y + p2.y) / 2;
    let corridor_pts = if src_side == dst_side {
        match src_side {
            PortSide::Top => {
                let y = p1.y.min(p2.y);
                vec![
                    src_pt,
                    IntPoint::new(p1.x, y),
                    IntPoint::new(p2.x, y),
                    dst_pt,
                ]
            }
            PortSide::Bottom => {
                let y = p1.y.max(p2.y);
                vec![
                    src_pt,
                    IntPoint::new(p1.x, y),
                    IntPoint::new(p2.x, y),
                    dst_pt,
                ]
            }
            PortSide::Left => {
                let x = p1.x.min(p2.x);
                vec![
                    src_pt,
                    IntPoint::new(x, p1.y),
                    IntPoint::new(x, p2.y),
                    dst_pt,
                ]
            }
            PortSide::Right => {
                let x = p1.x.max(p2.x);
                vec![
                    src_pt,
                    IntPoint::new(x, p1.y),
                    IntPoint::new(x, p2.y),
                    dst_pt,
                ]
            }
        }
    } else if matches!(src_side, PortSide::Left | PortSide::Right)
        && matches!(dst_side, PortSide::Left | PortSide::Right)
    {
        vec![
            src_pt,
            p1,
            IntPoint::new(mid_x, p1.y),
            IntPoint::new(mid_x, p2.y),
            p2,
            dst_pt,
        ]
    } else if matches!(src_side, PortSide::Top | PortSide::Bottom)
        && matches!(dst_side, PortSide::Top | PortSide::Bottom)
    {
        vec![
            src_pt,
            p1,
            IntPoint::new(p1.x, mid_y),
            IntPoint::new(p2.x, mid_y),
            p2,
            dst_pt,
        ]
    } else if matches!(src_side, PortSide::Left | PortSide::Right) {
        vec![src_pt, p1, IntPoint::new(p2.x, p1.y), p2, dst_pt]
    } else {
        vec![src_pt, p1, IntPoint::new(p1.x, p2.y), p2, dst_pt]
    };

    let mut hard_hits = 0u32;
    let mut header_hits = 0u32;
    let mut length = 0i64;
    for w in corridor_pts.windows(2) {
        let seg = Segment::new(w[0], w[1]);
        length = length.saturating_add(seg.length());
        if index.seg_hits_hard(seg, extra_hard) {
            hard_hits += 1;
        }
        if index.seg_hits_header(seg) {
            header_hits += 1;
        }
    }
    let min_bends = u32::try_from(corridor_pts.len().saturating_sub(2)).unwrap_or(4);
    (hard_hits, header_hits, u_turn_count, min_bends, length)
}
