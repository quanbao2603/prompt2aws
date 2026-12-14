//! Per-edge hard obstacles, soft penalty zones, and outward port-to-grid stub snapping.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use p2a_schema::layout::PortSide;
use p2a_schema::FlowDirection;

use crate::geometry::{IntPoint, IntRect, Segment};
use crate::hierarchy::{EdgeHierarchyKind, Hierarchy};
use crate::result::{AnnotationGeometry, ContainerGeometry, NodeGeometry};
use crate::scene::SceneEdge;

use super::{GridDir, GridSpec};

pub(crate) struct PrecomputedGridMasks {
    grid: GridSpec,
    pub(super) blocked_cell: Vec<u8>,
    pub(super) blocked_edge_h: Vec<u8>,
    pub(super) blocked_edge_v: Vec<u8>,
    /// Packed `(along_count << 16) | cross_count` for each horizontal/vertical grid step.
    pub(super) border_mask_h: Vec<u32>,
    pub(super) border_mask_v: Vec<u32>,
}

impl PrecomputedGridMasks {
    pub(super) fn matches_grid(&self, grid: GridSpec) -> bool {
        self.grid.step == grid.step
            && self.grid.ox == grid.ox
            && self.grid.oy == grid.oy
            && self.grid.w == grid.w
            && self.grid.h == grid.h
    }

    pub(super) fn build(grid: GridSpec, ctx: &EdgeObstacleContext) -> Self {
        let (gw, gh) = (grid.w.max(0) as usize, grid.h.max(0) as usize);
        let h_edges = gw.saturating_sub(1).saturating_mul(gh);
        let v_edges = gw.saturating_mul(gh.saturating_sub(1));
        let mut masks = Self {
            grid,
            blocked_cell: vec![0u8; gw.saturating_mul(gh)],
            blocked_edge_h: vec![0u8; h_edges],
            blocked_edge_v: vec![0u8; v_edges],
            border_mask_h: vec![0u32; h_edges],
            border_mask_v: vec![0u32; v_edges],
        };
        for r in ctx.hard_rects.iter().filter(|r| !r.is_empty()) {
            mark_hard_cells_and_edges(grid, *r, &mut masks);
        }
        for r in &ctx.container_outers {
            mark_border_masks(grid, *r, &mut masks.border_mask_h, &mut masks.border_mask_v);
        }
        masks
    }
}

pub(crate) struct EdgeObstacleContext {
    pub hard_rects: Vec<IntRect>,
    pub near_rects: Vec<IntRect>,
    pub header_rects: Vec<IntRect>,
    pub container_outers: Vec<IntRect>,
    pub unrelated_container_rects: Vec<IntRect>,
    pub is_reverse_flow: bool,
    pub is_long_reverse_flow: bool,
    pub lca_rect: Option<IntRect>,
    precomputed: OnceLock<PrecomputedGridMasks>,
}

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
        let mut near_rects = Vec::new();
        let mut header_rects = Vec::new();
        let mut container_outers = Vec::new();
        let mut unrelated_container_rects = Vec::new();

        // All nodes have 2-rect obstacles (body + label).
        // Even endpoints are marked hard for the *interior* A* grid so routes never loop back through them.
        for n in nodes.values() {
            hard_rects.push(n.body_rect);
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

        // Exempt endpoint entities and their full ancestor chains from unrelated-container penalties
        // so edges inside their own enclosing containers are never penalized.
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

            // Node -> Container (e.g. e09) or Container -> external Node: block container interior
            // so the edge enters from the outside boundary!
            if (is_target_container || is_source_container) && !is_anc_desc {
                hard_rects.push(c.outer_rect);
            } else {
                header_rects.push(c.header_rect);
            }
            if !related_ids.contains(&c.id) {
                unrelated_container_rects.push(c.outer_rect);
            }
        }

        // Annotations finalized before routing act as hard routing obstacles so wires avoid them.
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
            hard_rects,
            near_rects,
            header_rects,
            container_outers,
            unrelated_container_rects,
            is_reverse_flow,
            is_long_reverse_flow,
            lca_rect,
            precomputed: OnceLock::new(),
        }
    }

    pub(crate) fn precomputed_masks(&self, grid: GridSpec) -> Option<&PrecomputedGridMasks> {
        let masks = self
            .precomputed
            .get_or_init(|| PrecomputedGridMasks::build(grid, self));
        masks.matches_grid(grid).then_some(masks)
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

pub(crate) fn snap_port_to_grid_stub(
    port: IntPoint,
    side: PortSide,
    grid: GridSpec,
    ctx: &EdgeObstacleContext,
    clearance: i32,
) -> (Vec<IntPoint>, (i32, i32)) {
    let (dx, dy) = GridDir::from_port_side(side).delta();
    let push = clearance.max(grid.step);

    // Search along outward ray for the first free grid cell whose stub doesn't hit a hard obstacle.
    for mult in 1..=6 {
        let probe_x = port.x.saturating_add(dx * push * mult);
        let probe_y = port.y.saturating_add(dy * push * mult);
        let gx = ((probe_x - grid.ox + grid.step / 2) / grid.step).clamp(0, grid.w - 1);
        let gy = ((probe_y - grid.oy + grid.step / 2) / grid.step).clamp(0, grid.h - 1);
        let gp = grid.cell_point(gx, gy);

        if ctx.point_inside_hard(gp) {
            continue;
        }
        // Build orthogonal stub from port -> mid -> gp leaving along `side`.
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

    // Fallback nearest clamped cell along outward direction.
    let probe_x = port.x.saturating_add(dx * push);
    let probe_y = port.y.saturating_add(dy * push);
    let gx = ((probe_x - grid.ox + grid.step / 2) / grid.step).clamp(0, grid.w - 1);
    let gy = ((probe_y - grid.oy + grid.step / 2) / grid.step).clamp(0, grid.h - 1);
    (vec![port], (gx, gy))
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

fn grid_span(lo: i32, hi: i32, origin: i32, step: i32, max_idx: i32) -> (i32, i32) {
    if max_idx < 0 || step <= 0 {
        return (1, 0);
    }
    let a = ((lo - origin).div_euclid(step) - 1).clamp(0, max_idx);
    let b = ((hi - origin).div_euclid(step) + 1).clamp(0, max_idx);
    (a, b)
}

fn mark_hard_cells_and_edges(grid: GridSpec, r: IntRect, m: &mut PrecomputedGridMasks) {
    let gw = grid.w as usize;
    let (gx0, gx1) = grid_span(r.x, r.right(), grid.ox, grid.step, grid.w - 1);
    let (gy0, gy1) = grid_span(r.y, r.bottom(), grid.oy, grid.step, grid.h - 1);
    let (hx0, hx1) = grid_span(r.x, r.right(), grid.ox, grid.step, grid.w - 2);
    for gy in gy0..=gy1 {
        let py = grid.oy + gy * grid.step;
        if py <= r.y || py >= r.bottom() {
            continue;
        }
        let row = (gy as usize) * gw;
        for gx in gx0..=gx1 {
            let px = grid.ox + gx * grid.step;
            if px > r.x && px < r.right() {
                m.blocked_cell[row + (gx as usize)] = 1;
            }
        }
        if grid.w >= 2 {
            let h_row = (gy as usize) * (gw - 1);
            for gx in hx0..=hx1 {
                let px_l = grid.ox + gx * grid.step;
                if px_l < r.right() && px_l + grid.step > r.x {
                    m.blocked_edge_h[h_row + (gx as usize)] = 1;
                }
            }
        }
    }
    if grid.h >= 2 {
        let (vy0, vy1) = grid_span(r.y, r.bottom(), grid.oy, grid.step, grid.h - 2);
        for gy in vy0..=vy1 {
            let py_t = grid.oy + gy * grid.step;
            if py_t >= r.bottom() || py_t + grid.step <= r.y {
                continue;
            }
            let v_row = (gy as usize) * gw;
            for gx in gx0..=gx1 {
                let px = grid.ox + gx * grid.step;
                if px > r.x && px < r.right() {
                    m.blocked_edge_v[v_row + (gx as usize)] = 1;
                }
            }
        }
    }
}

fn grid_line_idx(coord: i32, origin: i32, step: i32, limit: i32) -> Option<i32> {
    if (coord - origin).rem_euclid(step) != 0 {
        return None;
    }
    let idx = (coord - origin).div_euclid(step);
    (idx >= 0 && idx < limit).then_some(idx)
}

fn mark_border_masks(grid: GridSpec, r: IntRect, mask_h: &mut [u32], mask_v: &mut [u32]) {
    let gw = grid.w as usize;
    let bump = |slice: &mut [u32], idx: usize, v: u32| slice[idx] = slice[idx].saturating_add(v);
    if grid.w >= 2 {
        let (hx0, hx1) = grid_span(r.x, r.right(), grid.ox, grid.step, grid.w - 2);
        let top = grid_line_idx(r.y, grid.oy, grid.step, grid.h);
        let bot = (r.bottom() != r.y)
            .then(|| grid_line_idx(r.bottom(), grid.oy, grid.step, grid.h))
            .flatten();
        for gy in [top, bot].into_iter().flatten() {
            for gx in hx0..=hx1 {
                let px_l = grid.ox + gx * grid.step;
                if px_l.max(r.x) < (px_l + grid.step).min(r.right()) {
                    bump(mask_h, (gy as usize) * (gw - 1) + (gx as usize), 1 << 16);
                }
            }
        }
        let (gy0, gy1) = grid_span(r.y, r.bottom(), grid.oy, grid.step, grid.h - 1);
        let (l0, l1) = grid_span(r.x, r.x, grid.ox, grid.step, grid.w - 2);
        let (r0, r1) = grid_span(r.right(), r.right(), grid.ox, grid.step, grid.w - 2);
        for gy in gy0..=gy1 {
            let py = grid.oy + gy * grid.step;
            if py <= r.y || py >= r.bottom() {
                continue;
            }
            for gx in (l0..=l1).chain(r0.max(l1 + 1)..=r1) {
                if r.contains_point_strict(grid.cell_point(gx, gy))
                    != r.contains_point_strict(grid.cell_point(gx + 1, gy))
                {
                    bump(mask_h, (gy as usize) * (gw - 1) + (gx as usize), 1);
                }
            }
        }
    }
    if grid.h >= 2 {
        let (vy0, vy1) = grid_span(r.y, r.bottom(), grid.oy, grid.step, grid.h - 2);
        let left = grid_line_idx(r.x, grid.ox, grid.step, grid.w);
        let right = (r.right() != r.x)
            .then(|| grid_line_idx(r.right(), grid.ox, grid.step, grid.w))
            .flatten();
        for gx in [left, right].into_iter().flatten() {
            for gy in vy0..=vy1 {
                let py_t = grid.oy + gy * grid.step;
                if py_t.max(r.y) < (py_t + grid.step).min(r.bottom()) {
                    bump(mask_v, (gy as usize) * gw + (gx as usize), 1 << 16);
                }
            }
        }
        let (gx0, gx1) = grid_span(r.x, r.right(), grid.ox, grid.step, grid.w - 1);
        let (t0, t1) = grid_span(r.y, r.y, grid.oy, grid.step, grid.h - 2);
        let (b0, b1) = grid_span(r.bottom(), r.bottom(), grid.oy, grid.step, grid.h - 2);
        for gy in (t0..=t1).chain(b0.max(t1 + 1)..=b1) {
            for gx in gx0..=gx1 {
                let px = grid.ox + gx * grid.step;
                if px > r.x
                    && px < r.right()
                    && r.contains_point_strict(grid.cell_point(gx, gy))
                        != r.contains_point_strict(grid.cell_point(gx, gy + 1))
                {
                    bump(mask_v, (gy as usize) * gw + (gx as usize), 1);
                }
            }
        }
    }
}
