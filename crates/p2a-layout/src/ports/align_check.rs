//! Endpoint zone, candidate ranking, and obstacle checks for opposite-face port alignment.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::PortSide;
use p2a_schema::FlowDirection;

use crate::geometry::{IntPoint, IntRect, Segment};
use crate::hierarchy::Hierarchy;
use crate::result::{ContainerGeometry, NodeGeometry};
use crate::scene::SceneEdge;

use super::corridor::{has_clear_outward_stub, CorridorObstacleIndex};
use super::{entity_anchor_box, side_key, side_usable_span};

pub(super) type FacePortEntry = (String, bool, i32);
pub(super) type FacePortsMap = BTreeMap<(String, u8), Vec<FacePortEntry>>;

pub(super) struct EndpointPlan {
    pub cur_along: i32,
    pub fixed_coord: i32,
    pub start: i32,
    pub usable_len: i32,
    pub is_horizontal_face: bool,
    pub lo: i32,
    pub hi: i32,
    pub center: i32,
}

impl EndpointPlan {
    pub fn point_at(&self, along: i32) -> IntPoint {
        if self.is_horizontal_face {
            IntPoint::new(along, self.fixed_coord)
        } else {
            IntPoint::new(self.fixed_coord, along)
        }
    }

    pub fn permille_at(&self, along: i32) -> u16 {
        if self.usable_len <= 0 {
            return 500;
        }
        let val = i64::from(along.saturating_sub(self.start)) * 1000 / i64::from(self.usable_len);
        u16::try_from(val.clamp(0, 1000)).unwrap_or(500)
    }
}

pub(super) struct EndpointQuery<'a> {
    pub entity_id: &'a str,
    pub edge_id: &'a str,
    pub is_source: bool,
    pub side: PortSide,
    pub cur_point: IntPoint,
    pub is_pinned: bool,
    pub grid: i32,
}

pub(super) struct CandidateCheck<'a> {
    pub straight_seg: Segment,
    pub src_pt: IntPoint,
    pub src_side: PortSide,
    pub dst_pt: IntPoint,
    pub dst_side: PortSide,
    pub extra_hard: &'a [IntRect],
    pub is_reverse: bool,
    pub related_ids: &'a BTreeSet<String>,
    pub obstacle_index: &'a CorridorObstacleIndex,
    pub clearance: i32,
    pub containers: &'a BTreeMap<String, ContainerGeometry>,
    pub claimed_segments: &'a [Segment],
}

pub(super) fn along_of(pt: IntPoint, is_horizontal_face: bool) -> i32 {
    if is_horizontal_face {
        pt.x
    } else {
        pt.y
    }
}

pub(super) fn build_endpoint_plan(
    q: EndpointQuery<'_>,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
    face_ports: &FacePortsMap,
) -> Option<EndpointPlan> {
    let is_horizontal_face = matches!(q.side, PortSide::Top | PortSide::Bottom);
    let cur_along = along_of(q.cur_point, is_horizontal_face);
    let (fixed_coord, start, end) = side_usable_span(q.entity_id, q.side, containers, nodes);
    let usable_len = end.saturating_sub(start).max(0);
    let center = start.saturating_add(usable_len / 2);

    let (zone_lo, zone_hi) = if nodes.contains_key(q.entity_id) {
        let half_zone = (usable_len.saturating_mul(3) / 10).max(q.grid);
        (
            center.saturating_sub(half_zone).max(start),
            center.saturating_add(half_zone).min(end),
        )
    } else if containers.contains_key(q.entity_id) {
        (start, end)
    } else {
        return None;
    };

    let (lo, hi) = if q.is_pinned {
        (cur_along, cur_along)
    } else {
        let min_gap = q.grid.max(6);
        let mut crowded = false;
        let mut pred: Option<i32> = None;
        let mut succ: Option<i32> = None;
        if let Some(siblings) = face_ports.get(&(q.entity_id.to_string(), side_key(q.side))) {
            for (oid, os, sib_along) in siblings {
                if oid == q.edge_id && *os == q.is_source {
                    continue;
                }
                if (sib_along - cur_along).abs() < min_gap {
                    crowded = true;
                    break;
                }
                if *sib_along < cur_along {
                    pred = Some(pred.map_or(*sib_along, |p| p.max(*sib_along)));
                } else if *sib_along > cur_along {
                    succ = Some(succ.map_or(*sib_along, |s| s.min(*sib_along)));
                }
            }
        }
        if crowded {
            (cur_along, cur_along)
        } else {
            let lo = pred
                .map_or(start, |p| p.saturating_add(min_gap))
                .max(zone_lo);
            let hi = succ.map_or(end, |s| s.saturating_sub(min_gap)).min(zone_hi);
            if lo > hi {
                return None;
            }
            (lo, hi)
        }
    };

    Some(EndpointPlan {
        cur_along,
        fixed_coord,
        start,
        usable_len,
        is_horizontal_face,
        lo,
        hi,
        center,
    })
}

pub(super) fn build_ranked_candidates(
    cand_lo: i32,
    cand_hi: i32,
    grid: i32,
    pinned_alongs: &[i32],
    has_pinned_end: bool,
    src_center: i32,
    dst_center: i32,
) -> Vec<i32> {
    let mut candidates: Vec<i32> = Vec::new();
    if has_pinned_end {
        for &p in pinned_alongs {
            if p >= cand_lo && p <= cand_hi {
                candidates.push(p);
            }
        }
    }
    let mut g = cand_lo
        .saturating_add(grid - 1)
        .div_euclid(grid)
        .saturating_mul(grid);
    while g <= cand_hi && candidates.len() < 256 {
        candidates.push(g);
        let Some(next) = g.checked_add(grid) else {
            break;
        };
        if next <= g {
            break;
        }
        g = next;
    }
    candidates.sort_unstable();
    candidates.dedup();
    let mid_center = src_center.saturating_add(dst_center) / 2;
    candidates.sort_by_key(|&c| {
        let (ds, dd) = ((c - src_center).abs(), (c - dst_center).abs());
        (ds.saturating_add(dd), ds.max(dd), (c - mid_center).abs(), c)
    });
    candidates
}

pub(super) fn collect_endpoint_container_hard(
    edge: &SceneEdge,
    containers: &BTreeMap<String, ContainerGeometry>,
) -> Vec<IntRect> {
    let mut extra = Vec::new();
    if let Some(c) = containers.get(&edge.effective_from) {
        extra.push(c.outer_rect);
    }
    if let Some(c) = containers.get(&edge.effective_to) {
        extra.push(c.outer_rect);
    }
    extra
}

pub(super) fn collect_related_ids(edge: &SceneEdge, hierarchy: &Hierarchy) -> BTreeSet<String> {
    let mut related: BTreeSet<String> = BTreeSet::new();
    related.insert(edge.effective_from.clone());
    related.insert(edge.effective_to.clone());
    for anc in hierarchy.ancestors_of(&edge.effective_from) {
        related.insert(anc);
    }
    for anc in hierarchy.ancestors_of(&edge.effective_to) {
        related.insert(anc);
    }
    related
}

pub(super) fn detect_reverse_flow(
    edge: &SceneEdge,
    direction: FlowDirection,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> bool {
    let src = entity_anchor_box(&edge.effective_from, containers, nodes);
    let dst = entity_anchor_box(&edge.effective_to, containers, nodes);
    if src.is_empty() || dst.is_empty() {
        return false;
    }
    let (sc, dc) = (src.center(), dst.center());
    let reverse_span = match direction {
        FlowDirection::Lr => sc.x.saturating_sub(dc.x),
        FlowDirection::Rl => dc.x.saturating_sub(sc.x),
        FlowDirection::Tb => sc.y.saturating_sub(dc.y),
        FlowDirection::Bt => dc.y.saturating_sub(sc.y),
    };
    reverse_span > 0
}

fn segment_runs_along_border(seg: Segment, r: IntRect) -> bool {
    if seg.is_horizontal() && (seg.a.y == r.y || seg.a.y == r.bottom()) {
        let (s0, s1) = (seg.a.x.min(seg.b.x), seg.a.x.max(seg.b.x));
        s0.max(r.x) < s1.min(r.right())
    } else if seg.is_vertical() && (seg.a.x == r.x || seg.a.x == r.right()) {
        let (s0, s1) = (seg.a.y.min(seg.b.y), seg.a.y.max(seg.b.y));
        s0.max(r.y) < s1.min(r.bottom())
    } else {
        false
    }
}

pub(super) fn is_clean_straight_candidate(check: &CandidateCheck<'_>) -> bool {
    if check
        .obstacle_index
        .seg_hits_hard(check.straight_seg, check.extra_hard)
        || check.obstacle_index.seg_hits_header(check.straight_seg)
        || check
            .containers
            .values()
            .any(|c| segment_runs_along_border(check.straight_seg, c.outer_rect))
    {
        return false;
    }
    if check.is_reverse
        && check.containers.values().any(|c| {
            !check.related_ids.contains(&c.id)
                && check
                    .straight_seg
                    .orthogonal_intersects_rect_interior(c.outer_rect)
        })
    {
        return false;
    }
    has_clear_outward_stub(
        check.src_pt,
        check.src_side,
        check.obstacle_index,
        check.extra_hard,
        check.clearance,
    ) && has_clear_outward_stub(
        check.dst_pt,
        check.dst_side,
        check.obstacle_index,
        check.extra_hard,
        check.clearance,
    ) && !check
        .claimed_segments
        .iter()
        .any(|s| s.collinear_overlaps(check.straight_seg))
}
