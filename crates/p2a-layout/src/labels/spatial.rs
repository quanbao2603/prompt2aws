//! Deterministic spatial buckets for bounded edge-label collision checks.

use std::collections::{BTreeMap, BTreeSet};

use crate::geometry::{IntRect, Segment};
use crate::result::{AnnotationGeometry, ContainerGeometry, EdgeRoute, NodeGeometry};

pub(super) const BUCKET_SIZE: i32 = 128;
const MAX_CORRIDOR_GAP: i32 = 420;
const CORRIDOR_ALIGN_PAD: i32 = 64;

pub(super) struct WireSeg {
    pub edge_idx: usize,
    pub seg_idx: usize,
    pub seg: Segment,
}

pub(super) struct UnrelatedCorridor {
    pub from_id: String,
    pub to_id: String,
    pub rect: IntRect,
}

struct CorridorBuckets {
    corridors: Vec<UnrelatedCorridor>,
    cells: BTreeMap<(i32, i32), Vec<usize>>,
}

pub(super) struct SpatialBuckets {
    pub hard_rects: Vec<IntRect>,
    pub hard_cells: BTreeMap<(i32, i32), Vec<usize>>,
    pub label_rects: Vec<IntRect>,
    pub label_cells: BTreeMap<(i32, i32), Vec<usize>>,
    pub placed_edge_label_rects: Vec<IntRect>,
    pub placed_edge_label_cells: BTreeMap<(i32, i32), Vec<usize>>,
    pub wire_segs: Vec<WireSeg>,
    pub wire_cells: BTreeMap<(i32, i32), Vec<usize>>,
    pub corridors: Vec<UnrelatedCorridor>,
    pub corridor_cells: BTreeMap<(i32, i32), Vec<usize>>,
    pub hard_stamp: Vec<u32>,
    pub label_stamp: Vec<u32>,
    pub placed_edge_label_stamp: Vec<u32>,
    pub wire_stamp: Vec<u32>,
    pub corridor_stamp: Vec<u32>,
    pub stamp_gen: u32,
}

impl SpatialBuckets {
    pub(super) fn build(
        containers: &BTreeMap<String, ContainerGeometry>,
        nodes: &BTreeMap<String, NodeGeometry>,
        annotations: &BTreeMap<String, AnnotationGeometry>,
        edges: &BTreeMap<String, EdgeRoute>,
    ) -> Self {
        let mut hard_rects = Vec::new();
        let mut hard_cells: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
        let mut label_rects = Vec::new();
        let mut label_cells: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();

        for n in nodes.values() {
            push_rect_bucket(&mut hard_rects, &mut hard_cells, n.body_rect);
            if !n.label_rect.is_empty() {
                push_rect_bucket(&mut label_rects, &mut label_cells, n.label_rect);
            }
        }
        for c in containers.values() {
            push_rect_bucket(&mut hard_rects, &mut hard_cells, c.header_rect);
        }
        for a in annotations.values() {
            if !a.rect.is_empty() {
                push_rect_bucket(&mut label_rects, &mut label_cells, a.rect);
            }
        }

        let mut wire_segs = Vec::new();
        let mut wire_cells: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
        for (edge_idx, route) in edges.values().enumerate() {
            for (seg_idx, win) in route.points.windows(2).enumerate() {
                let seg = Segment::new(win[0], win[1]);
                let idx = wire_segs.len();
                wire_segs.push(WireSeg {
                    edge_idx,
                    seg_idx,
                    seg,
                });
                let r = IntRect::new(
                    seg.a.x.min(seg.b.x),
                    seg.a.y.min(seg.b.y),
                    (seg.a.x - seg.b.x).abs().max(1),
                    (seg.a.y - seg.b.y).abs().max(1),
                );
                insert_rect_into_cells(&mut wire_cells, r, idx);
            }
        }

        let corridor_buckets = build_unrelated_corridors(nodes, edges);
        let hard_len = hard_rects.len();
        let label_len = label_rects.len();
        let wire_len = wire_segs.len();
        let corridor_len = corridor_buckets.corridors.len();
        Self {
            hard_rects,
            hard_cells,
            label_rects,
            label_cells,
            placed_edge_label_rects: Vec::new(),
            placed_edge_label_cells: BTreeMap::new(),
            wire_segs,
            wire_cells,
            corridors: corridor_buckets.corridors,
            corridor_cells: corridor_buckets.cells,
            hard_stamp: vec![0; hard_len],
            label_stamp: vec![0; label_len],
            placed_edge_label_stamp: Vec::new(),
            wire_stamp: vec![0; wire_len],
            corridor_stamp: vec![0; corridor_len],
            stamp_gen: 0,
        }
    }

    pub(super) fn insert_placed_edge_label(&mut self, rect: IntRect, proximity_pad: i32) {
        let idx = self.label_rects.len();
        self.label_rects.push(rect);
        self.label_stamp.push(0);
        insert_rect_into_cells(&mut self.label_cells, rect, idx);

        if !rect.is_empty() && proximity_pad > 0 {
            let padded = IntRect::new(
                rect.x.saturating_sub(proximity_pad),
                rect.y.saturating_sub(proximity_pad),
                rect.w.saturating_add(proximity_pad.saturating_mul(2)),
                rect.h.saturating_add(proximity_pad.saturating_mul(2)),
            );
            let p_idx = self.placed_edge_label_rects.len();
            self.placed_edge_label_rects.push(padded);
            self.placed_edge_label_stamp.push(0);
            insert_rect_into_cells(&mut self.placed_edge_label_cells, padded, p_idx);
        }
    }

    pub(super) fn next_gen(&mut self) -> u32 {
        if self.stamp_gen == u32::MAX {
            self.hard_stamp.fill(0);
            self.label_stamp.fill(0);
            self.placed_edge_label_stamp.fill(0);
            self.wire_stamp.fill(0);
            self.corridor_stamp.fill(0);
            self.stamp_gen = 1;
        } else {
            self.stamp_gen += 1;
        }
        self.stamp_gen
    }
}

fn build_unrelated_corridors(
    nodes: &BTreeMap<String, NodeGeometry>,
    edges: &BTreeMap<String, EdgeRoute>,
) -> CorridorBuckets {
    let mut corridors = Vec::new();
    let mut corridor_cells: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
    let mut seen_pairs: BTreeSet<(String, String)> = BTreeSet::new();

    for route in edges.values() {
        if route.effective_from == route.effective_to {
            continue;
        }
        let (Some(na), Some(nb)) = (
            nodes.get(&route.effective_from),
            nodes.get(&route.effective_to),
        ) else {
            continue;
        };
        let key = if route.effective_from <= route.effective_to {
            (route.effective_from.clone(), route.effective_to.clone())
        } else {
            (route.effective_to.clone(), route.effective_from.clone())
        };
        if !seen_pairs.insert(key) {
            continue;
        }
        if let Some(rect) = facing_node_corridor_rect(na.body_rect, nb.body_rect) {
            let idx = corridors.len();
            corridors.push(UnrelatedCorridor {
                from_id: route.effective_from.clone(),
                to_id: route.effective_to.clone(),
                rect,
            });
            insert_rect_into_cells(&mut corridor_cells, rect, idx);
        }
    }
    CorridorBuckets {
        corridors,
        cells: corridor_cells,
    }
}

fn facing_node_corridor_rect(a: IntRect, b: IntRect) -> Option<IntRect> {
    let ac = a.center();
    let bc = b.center();
    let (left, right) = if a.x <= b.x { (a, b) } else { (b, a) };
    let gap_x = right.x.saturating_sub(left.right());
    if gap_x > 0
        && gap_x <= MAX_CORRIDOR_GAP
        && (ac.y - bc.y).abs() <= a.h.max(b.h).saturating_add(CORRIDOR_ALIGN_PAD)
    {
        let y_top = a.y.min(b.y);
        let y_bot = a.bottom().max(b.bottom());
        let h = y_bot.saturating_sub(y_top);
        if h > 0 {
            return Some(IntRect::new(left.right(), y_top, gap_x, h));
        }
    }
    let (top, bot) = if a.y <= b.y { (a, b) } else { (b, a) };
    let gap_y = bot.y.saturating_sub(top.bottom());
    if gap_y > 0
        && gap_y <= MAX_CORRIDOR_GAP
        && (ac.x - bc.x).abs() <= a.w.max(b.w).saturating_add(CORRIDOR_ALIGN_PAD)
    {
        let x_left = a.x.min(b.x);
        let x_right = a.right().max(b.right());
        let w = x_right.saturating_sub(x_left);
        if w > 0 {
            return Some(IntRect::new(x_left, top.bottom(), w, gap_y));
        }
    }
    None
}

fn push_rect_bucket(
    rects: &mut Vec<IntRect>,
    cells: &mut BTreeMap<(i32, i32), Vec<usize>>,
    rect: IntRect,
) {
    if rect.is_empty() {
        return;
    }
    let idx = rects.len();
    rects.push(rect);
    insert_rect_into_cells(cells, rect, idx);
}

fn insert_rect_into_cells(cells: &mut BTreeMap<(i32, i32), Vec<usize>>, rect: IntRect, idx: usize) {
    let bx0 = rect.x.div_euclid(BUCKET_SIZE);
    let bx1 = rect.right().div_euclid(BUCKET_SIZE);
    let by0 = rect.y.div_euclid(BUCKET_SIZE);
    let by1 = rect.bottom().div_euclid(BUCKET_SIZE);
    for bx in bx0..=bx1 {
        for by in by0..=by1 {
            cells.entry((bx, by)).or_default().push(idx);
        }
    }
}
