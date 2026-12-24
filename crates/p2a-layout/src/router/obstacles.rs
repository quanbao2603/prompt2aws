//! Per-edge hard obstacles and soft penalty zones for orthogonal routing.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

use p2a_schema::FlowDirection;

use crate::geometry::{IntPoint, IntRect, Segment};
use crate::hierarchy::{EdgeHierarchyKind, Hierarchy};
use crate::result::{AnnotationGeometry, ContainerGeometry, NodeGeometry};
use crate::scene::SceneEdge;

use super::grid::GridSpec;

static NEXT_CTX_ID: AtomicU64 = AtomicU64::new(1);

pub(crate) struct EdgeObstacleContext {
    context_id: u64,
    hard_rects: Vec<IntRect>,
    node_body_rects: Vec<IntRect>,
    near_rects: Vec<IntRect>,
    header_rects: Vec<IntRect>,
    container_outers: Vec<IntRect>,
    unrelated_container_rects: Vec<IntRect>,
    is_reverse_flow: bool,
    is_long_reverse_flow: bool,
    lca_rect: Option<IntRect>,
}

pub(super) const SOFT_CHANNEL_NEAR: u8 = 0;
pub(super) const SOFT_CHANNEL_HEADER: u8 = 1;
pub(super) const SOFT_CHANNEL_UNRELATED: u8 = 2;
pub(super) const INTERIOR_PENALTY_DEFAULT: i32 = 24;
pub(super) const INTERIOR_PENALTY_LONG_REVERSE: i32 = 40;

impl EdgeObstacleContext {
    pub(crate) fn build(
        edge: &SceneEdge,
        hierarchy: &Hierarchy,
        containers: &BTreeMap<String, ContainerGeometry>,
        nodes: &BTreeMap<String, NodeGeometry>,
        annotations: &BTreeMap<String, AnnotationGeometry>,
        clearance: i32,
        direction: FlowDirection,
    ) -> Self {
        let mut hard_rects = Vec::new();
        let mut node_body_rects = Vec::new();
        let mut near_rects = Vec::new();
        let mut header_rects = Vec::new();
        let mut container_outers = Vec::new();
        let mut unrelated_container_rects = Vec::new();

        for n in nodes.values() {
            hard_rects.push(n.body_rect);
            node_body_rects.push(n.body_rect);
            if !n.label_rect.is_empty() {
                hard_rects.push(n.label_rect);
            }
            let is_endpoint = n.id == edge.effective_from || n.id == edge.effective_to;
            if !is_endpoint {
                near_rects.push(IntRect::new(
                    n.body_rect.x.saturating_sub(clearance),
                    n.body_rect.y.saturating_sub(clearance),
                    n.body_rect.w.saturating_add(clearance * 2),
                    n.body_rect.h.saturating_add(clearance * 2),
                ));
                if !n.label_rect.is_empty() {
                    near_rects.push(IntRect::new(
                        n.label_rect.x.saturating_sub(clearance),
                        n.label_rect.y.saturating_sub(clearance),
                        n.label_rect.w.saturating_add(clearance * 2),
                        n.label_rect.h.saturating_add(clearance * 2),
                    ));
                }
            }
        }

        let is_anc_desc = hierarchy
            .edge_info
            .get(&edge.id)
            .is_some_and(|i| i.kind == EdgeHierarchyKind::AncestorDescendant);

        let mut related_ids: BTreeSet<String> = BTreeSet::new();
        related_ids.insert(edge.effective_from.clone());
        related_ids.insert(edge.effective_to.clone());
        for anc in hierarchy.ancestors_of(&edge.effective_from) {
            related_ids.insert(anc);
        }
        for anc in hierarchy.ancestors_of(&edge.effective_to) {
            related_ids.insert(anc);
        }

        for c in containers.values() {
            container_outers.push(c.outer_rect);
            let is_target_container = c.id == edge.effective_to;
            let is_source_container = c.id == edge.effective_from;

            if (is_target_container || is_source_container) && !is_anc_desc {
                hard_rects.push(c.outer_rect);
            } else {
                header_rects.push(c.header_rect);
            }
            if !related_ids.contains(&c.id) {
                unrelated_container_rects.push(c.outer_rect);
            }
        }

        for a in annotations.values() {
            if !a.rect.is_empty() {
                hard_rects.push(a.rect);
                near_rects.push(IntRect::new(
                    a.rect.x.saturating_sub(clearance),
                    a.rect.y.saturating_sub(clearance),
                    a.rect.w.saturating_add(clearance * 2),
                    a.rect.h.saturating_add(clearance * 2),
                ));
            }
        }

        let lca_rect = hierarchy
            .edge_info
            .get(&edge.id)
            .and_then(|i| i.lca_scope.as_ref())
            .and_then(|cid| containers.get(cid))
            .map(|cg| cg.outer_rect);

        let (is_reverse_flow, is_long_reverse_flow) =
            detect_reverse_flow(edge, direction, containers, nodes);

        Self {
            context_id: NEXT_CTX_ID.fetch_add(1, Ordering::Relaxed),
            hard_rects,
            node_body_rects,
            near_rects,
            header_rects,
            container_outers,
            unrelated_container_rects,
            is_reverse_flow,
            is_long_reverse_flow,
            lca_rect,
        }
    }

    pub(crate) fn context_id(&self) -> u64 {
        self.context_id
    }

    pub(crate) fn point_inside_hard(&self, p: IntPoint) -> bool {
        self.hard_rects.iter().any(|r| r.contains_point_strict(p))
    }

    pub(crate) fn segment_hits_hard(&self, a: IntPoint, b: IntPoint) -> bool {
        let seg = Segment::new(a, b);
        self.hard_rects
            .iter()
            .any(|r| seg.orthogonal_intersects_rect_interior(*r))
    }

    pub(super) fn visit_mask_rects(&self, mut on_hard: impl FnMut(bool, IntRect)) {
        for &r in &self.hard_rects {
            on_hard(false, r);
        }
        for &r in &self.node_body_rects {
            on_hard(true, r);
        }
    }

    pub(super) fn visit_container_outer_rects(&self, mut on_outer: impl FnMut(IntRect)) {
        for &r in &self.container_outers {
            on_outer(r);
        }
    }

    pub(super) fn interior_penalty_for_soft_map(&self) -> i32 {
        if self.is_long_reverse_flow {
            INTERIOR_PENALTY_LONG_REVERSE
        } else if self.is_reverse_flow {
            INTERIOR_PENALTY_DEFAULT
        } else {
            0
        }
    }

    pub(super) fn stamp_soft_cost_grid(
        &self,
        grid: GridSpec,
        near_cost: i32,
        header_cost: i32,
        mut stamp_cell: impl FnMut(u8, usize, i32),
    ) {
        let interior_penalty = self.interior_penalty_for_soft_map();
        stamp_rect_list(
            grid,
            &self.near_rects,
            true,
            SOFT_CHANNEL_NEAR,
            near_cost,
            &mut stamp_cell,
        );
        stamp_rect_list(
            grid,
            &self.header_rects,
            false,
            SOFT_CHANNEL_HEADER,
            header_cost,
            &mut stamp_cell,
        );
        stamp_rect_list(
            grid,
            &self.unrelated_container_rects,
            false,
            SOFT_CHANNEL_UNRELATED,
            interior_penalty,
            &mut stamp_cell,
        );
    }

    pub(super) fn leaves_lca(&self, p: IntPoint) -> bool {
        self.lca_rect
            .is_some_and(|lca| !lca.contains_point_inclusive(p))
    }

    pub(super) fn border_penalty_for_segment(
        &self,
        seg: Segment,
        along_cost: i32,
        cross_cost: i32,
    ) -> i32 {
        let mut penalty = 0;
        for &r in &self.container_outers {
            if segment_runs_along_border(seg, r) {
                penalty += along_cost;
            } else if segment_crosses_border(seg, r) {
                penalty += cross_cost;
            }
        }
        penalty
    }

    pub(super) fn intersects_any_header(&self, seg: Segment) -> bool {
        self.header_rects
            .iter()
            .any(|r| seg.orthogonal_intersects_rect_interior(*r))
    }

    pub(super) fn intersects_any_unrelated_container(&self, seg: Segment) -> bool {
        self.unrelated_container_rects
            .iter()
            .any(|r| seg.orthogonal_intersects_rect_interior(*r))
    }

    pub(super) fn runs_along_any_container_border(&self, seg: Segment) -> bool {
        self.container_outers
            .iter()
            .any(|r| segment_runs_along_border(seg, *r))
    }

    pub(super) fn segment_rejected_by_soft_obstacles(&self, seg: Segment) -> bool {
        seg.orthogonal_intersects_rect_interior_any(&self.header_rects)
            || self.runs_along_any_container_border(seg)
            || (self.is_reverse_flow && self.intersects_any_unrelated_container(seg))
    }

    pub(super) fn audit_segment_headers(&self, seg: Segment) -> bool {
        self.intersects_any_header(seg)
    }

    pub(super) fn audit_segment_container_borders(&self, seg: Segment) -> (usize, usize) {
        let mut along = 0usize;
        let mut cross = 0usize;
        for &r in &self.container_outers {
            if segment_runs_along_border(seg, r) {
                along += 1;
            } else if segment_crosses_border(seg, r) {
                cross += 1;
            }
        }
        (along, cross)
    }

    pub(super) fn is_clean_outward_stub_geometry(
        &self,
        port: IntPoint,
        mid: IntPoint,
        gp: IntPoint,
        seg: Segment,
    ) -> bool {
        if self.header_rects.iter().any(|r| {
            seg.orthogonal_intersects_rect_interior(*r)
                || r.contains_point_strict(gp)
                || point_on_rect_border(gp, *r)
        }) {
            return false;
        }
        if self.container_outers.iter().any(|r| {
            segment_runs_along_border(seg, *r)
                || segment_crosses_border(seg, *r)
                || point_on_rect_border(gp, *r)
        }) {
            return false;
        }
        if self.intersects_any_unrelated_container(seg) {
            return false;
        }
        let first = Segment::new(port, mid);
        let second = Segment::new(mid, gp);
        !self
            .container_outers
            .iter()
            .any(|r| segment_runs_along_border(first, *r) || segment_runs_along_border(second, *r))
    }
}

trait RectInteriorExt {
    fn orthogonal_intersects_rect_interior_any(self, rects: &[IntRect]) -> bool;
}

impl RectInteriorExt for Segment {
    fn orthogonal_intersects_rect_interior_any(self, rects: &[IntRect]) -> bool {
        rects
            .iter()
            .any(|r| self.orthogonal_intersects_rect_interior(*r))
    }
}

fn stamp_rect_list(
    grid: GridSpec,
    rects: &[IntRect],
    inclusive: bool,
    channel: u8,
    cost: i32,
    stamp_cell: &mut impl FnMut(u8, usize, i32),
) {
    if cost <= 0 {
        return;
    }
    let gw = grid.w as usize;
    for r in rects {
        let gx0 = ((r.x - grid.ox) / grid.step).clamp(0, grid.w - 1);
        let gx1 = ((r.right() - grid.ox) / grid.step + 1).clamp(0, grid.w - 1);
        let gy0 = ((r.y - grid.oy) / grid.step).clamp(0, grid.h - 1);
        let gy1 = ((r.bottom() - grid.oy) / grid.step + 1).clamp(0, grid.h - 1);
        let (y_min, y_max, x_min, x_max) = if inclusive {
            (r.y, r.bottom(), r.x, r.right())
        } else {
            (r.y + 1, r.bottom() - 1, r.x + 1, r.right() - 1)
        };
        for gy in gy0..=gy1 {
            let py = grid.oy + gy * grid.step;
            if py < y_min || py > y_max {
                continue;
            }
            let row_base = (gy as usize) * gw;
            for gx in gx0..=gx1 {
                let px = grid.ox + gx * grid.step;
                if px < x_min || px > x_max {
                    continue;
                }
                stamp_cell(channel, row_base + (gx as usize), cost);
            }
        }
    }
}

fn point_on_rect_border(pt: IntPoint, r: IntRect) -> bool {
    let on_x = pt.x == r.x || pt.x == r.right();
    let on_y = pt.y == r.y || pt.y == r.bottom();
    (on_x && pt.y >= r.y && pt.y <= r.bottom()) || (on_y && pt.x >= r.x && pt.x <= r.right())
}

pub(super) fn segment_runs_along_border(seg: Segment, r: IntRect) -> bool {
    if seg.is_horizontal() && (seg.a.y == r.y || seg.a.y == r.bottom()) {
        let s0 = seg.a.x.min(seg.b.x);
        let s1 = seg.a.x.max(seg.b.x);
        s0.max(r.x) < s1.min(r.right())
    } else if seg.is_vertical() && (seg.a.x == r.x || seg.a.x == r.right()) {
        let s0 = seg.a.y.min(seg.b.y);
        let s1 = seg.a.y.max(seg.b.y);
        s0.max(r.y) < s1.min(r.bottom())
    } else {
        false
    }
}

pub(super) fn segment_crosses_border(seg: Segment, r: IntRect) -> bool {
    let a_in = r.contains_point_strict(seg.a);
    let b_in = r.contains_point_strict(seg.b);
    a_in != b_in
}

pub(super) fn polyline_intersects_unrelated_node(
    points: &[IntPoint],
    effective_from: &str,
    effective_to: &str,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> bool {
    for win in points.windows(2) {
        let seg = Segment::new(win[0], win[1]);
        for n in nodes.values() {
            if n.id == effective_from || n.id == effective_to {
                continue;
            }
            if seg.orthogonal_intersects_rect_interior(n.body_rect)
                || (!n.label_rect.is_empty()
                    && seg.orthogonal_intersects_rect_interior(n.label_rect))
            {
                return true;
            }
        }
    }
    false
}

fn entity_rect(
    id: &str,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> Option<IntRect> {
    containers
        .get(id)
        .map(|c| c.outer_rect)
        .or_else(|| nodes.get(id).map(|n| n.body_rect))
}

fn detect_reverse_flow(
    edge: &SceneEdge,
    direction: FlowDirection,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> (bool, bool) {
    let (Some(src), Some(dst)) = (
        entity_rect(&edge.effective_from, containers, nodes),
        entity_rect(&edge.effective_to, containers, nodes),
    ) else {
        return (false, false);
    };
    let sc = src.center();
    let dc = dst.center();
    let reverse_span = match direction {
        FlowDirection::Lr => sc.x.saturating_sub(dc.x),
        FlowDirection::Rl => dc.x.saturating_sub(sc.x),
        FlowDirection::Tb => sc.y.saturating_sub(dc.y),
        FlowDirection::Bt => dc.y.saturating_sub(sc.y),
    };
    (reverse_span > 0, reverse_span >= 160)
}
