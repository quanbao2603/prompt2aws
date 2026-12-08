//! Deterministic spatial buckets for bounded edge-label collision checks.

use std::collections::BTreeMap;

use crate::geometry::{IntRect, Segment};
use crate::result::{AnnotationGeometry, ContainerGeometry, EdgeRoute, NodeGeometry};

pub(super) const BUCKET_SIZE: i32 = 128;

pub(super) struct WireSeg {
    pub edge_idx: usize,
    pub seg_idx: usize,
    pub seg: Segment,
}

pub(super) struct SpatialBuckets {
    pub hard_rects: Vec<IntRect>,
    pub hard_cells: BTreeMap<(i32, i32), Vec<usize>>,
    pub label_rects: Vec<IntRect>,
    pub label_cells: BTreeMap<(i32, i32), Vec<usize>>,
    pub wire_segs: Vec<WireSeg>,
    pub wire_cells: BTreeMap<(i32, i32), Vec<usize>>,
    pub hard_stamp: Vec<u32>,
    pub label_stamp: Vec<u32>,
    pub wire_stamp: Vec<u32>,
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

        let hard_len = hard_rects.len();
        let label_len = label_rects.len();
        let wire_len = wire_segs.len();
        Self {
            hard_rects,
            hard_cells,
            label_rects,
            label_cells,
            wire_segs,
            wire_cells,
            hard_stamp: vec![0; hard_len],
            label_stamp: vec![0; label_len],
            wire_stamp: vec![0; wire_len],
            stamp_gen: 0,
        }
    }

    pub(super) fn insert_placed_edge_label(&mut self, rect: IntRect) {
        let idx = self.label_rects.len();
        self.label_rects.push(rect);
        self.label_stamp.push(0);
        insert_rect_into_cells(&mut self.label_cells, rect, idx);
    }

    pub(super) fn next_gen(&mut self) -> u32 {
        if self.stamp_gen == u32::MAX {
            self.hard_stamp.fill(0);
            self.label_stamp.fill(0);
            self.wire_stamp.fill(0);
            self.stamp_gen = 1;
        } else {
            self.stamp_gen += 1;
        }
        self.stamp_gen
    }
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
