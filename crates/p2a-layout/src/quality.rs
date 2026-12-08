//! P9.2: Pure integer hard-invariant & soft-metric quality auditor.

use std::collections::BTreeMap;

use p2a_schema::ValidationIssue;

use crate::codes;
use crate::geometry::{overlapping_rect_pairs, IntRect, Segment};
use crate::limits::LayoutLimits;
use crate::result::{
    AnnotationGeometry, ContainerGeometry, EdgeRoute, HardQualityMetrics, LayoutQualityMetrics,
    NodeGeometry, RouteOrigin, SoftQualityMetrics,
};
use crate::scene::Scene;

/// Input snapshot audited by [`compute_quality_metrics`].
#[derive(Debug)]
pub struct QualityAuditInput<'a> {
    pub scene: &'a Scene,
    pub bounds: IntRect,
    pub containers: &'a BTreeMap<String, ContainerGeometry>,
    pub nodes: &'a BTreeMap<String, NodeGeometry>,
    pub edges: &'a BTreeMap<String, EdgeRoute>,
    pub annotations: &'a BTreeMap<String, AnnotationGeometry>,
    pub diagnostics: &'a [ValidationIssue],
    pub fallback_routes: usize,
    pub label_search_checks: u64,
    pub label_search_budget_exhausted: bool,
    pub limits: &'a LayoutLimits,
}

pub fn compute_quality_metrics(input: &QualityAuditInput<'_>) -> LayoutQualityMetrics {
    let mut hard = HardQualityMetrics::default();
    let mut soft = SoftQualityMetrics {
        fallback_routes: input.fallback_routes,
        ..SoftQualityMetrics::default()
    };

    let node_list: Vec<&NodeGeometry> = input.nodes.values().collect();
    let edge_list: Vec<&EdgeRoute> = input.edges.values().collect();

    audit_coordinate_bounds(input, &mut hard);
    audit_node_and_container_overlaps(input.containers, &node_list, &mut hard);
    audit_containment_violations(input.containers, input.nodes, input.annotations, &mut hard);
    audit_edge_segments(&edge_list, &node_list, &mut hard, &mut soft);
    audit_edge_crossings(&edge_list, &mut hard, &mut soft);
    audit_soft_labels_and_summary(input, &node_list, &edge_list, &mut soft);
    let edge_label_metrics = audit_edge_label_metrics(input, &node_list, &edge_list);

    LayoutQualityMetrics {
        hard,
        soft,
        edge_label_body_overlaps: edge_label_metrics.body_overlaps,
        edge_label_header_overlaps: edge_label_metrics.header_overlaps,
        edge_label_annotation_overlaps: edge_label_metrics.annotation_overlaps,
        edge_label_label_overlaps: edge_label_metrics.label_overlaps,
        edge_label_foreign_wire_overlaps: edge_label_metrics.foreign_wire_overlaps,
        edge_label_own_wire_non_anchor_overlaps: edge_label_metrics.own_wire_non_anchor_overlaps,
        missing_visible_edge_labels: edge_label_metrics.missing_visible_edge_labels,
        truncated_edge_labels: edge_label_metrics.truncated_edge_labels,
        label_search_checks: input.label_search_checks,
        label_search_budget_exhausted: input.label_search_budget_exhausted,
    }
}

fn audit_coordinate_bounds(input: &QualityAuditInput<'_>, hard: &mut HardQualityMetrics) {
    let bound = input.limits.coord_bound;
    let check_rect = |r: IntRect, hard: &mut HardQualityMetrics| {
        if r.w < 0
            || r.h < 0
            || r.x < -bound
            || r.y < -bound
            || r.right() > bound
            || r.bottom() > bound
        {
            hard.non_finite_or_overflow += 1;
        }
    };
    check_rect(input.bounds, hard);
    for c in input.containers.values() {
        check_rect(c.outer_rect, hard);
    }
    for n in input.nodes.values() {
        check_rect(n.body_rect, hard);
        check_rect(n.label_rect, hard);
    }
}

fn audit_node_and_container_overlaps(
    containers: &BTreeMap<String, ContainerGeometry>,
    node_list: &[&NodeGeometry],
    hard: &mut HardQualityMetrics,
) {
    for i in 0..node_list.len() {
        for j in (i + 1)..node_list.len() {
            let a = node_list[i];
            let b = node_list[j];
            let overlaps = a.body_rect.intersects_strict(b.body_rect)
                || (!a.label_rect.is_empty() && a.label_rect.intersects_strict(b.body_rect))
                || (!b.label_rect.is_empty() && a.body_rect.intersects_strict(b.label_rect))
                || (!a.label_rect.is_empty()
                    && !b.label_rect.is_empty()
                    && a.label_rect.intersects_strict(b.label_rect));
            if overlaps {
                hard.node_overlaps += 1;
            }
        }
    }

    let container_list: Vec<&ContainerGeometry> = containers.values().collect();
    for i in 0..container_list.len() {
        for j in (i + 1)..container_list.len() {
            let a = container_list[i];
            let b = container_list[j];
            if a.parent == b.parent && a.outer_rect.intersects_strict(b.outer_rect) {
                hard.sibling_container_overlaps += 1;
            }
        }
    }
}

fn audit_containment_violations(
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
    annotations: &BTreeMap<String, AnnotationGeometry>,
    hard: &mut HardQualityMetrics,
) {
    for c in containers.values() {
        if let Some(pid) = &c.parent {
            if let Some(parent) = containers.get(pid) {
                if !parent.outer_rect.contains_rect(c.outer_rect) {
                    hard.containment_violations += 1;
                }
            }
        }
    }
    for n in nodes.values() {
        if let Some(pid) = &n.parent {
            if let Some(parent) = containers.get(pid) {
                if !parent.outer_rect.contains_rect(n.total_bounds()) {
                    hard.containment_violations += 1;
                }
            }
        }
    }
    for a in annotations.values() {
        if let Some(pid) = &a.parent {
            if let Some(parent) = containers.get(pid) {
                if !parent.outer_rect.contains_rect(a.rect) {
                    hard.containment_violations += 1;
                }
            }
        }
    }
}

fn audit_edge_segments(
    edge_list: &[&EdgeRoute],
    node_list: &[&NodeGeometry],
    hard: &mut HardQualityMetrics,
    soft: &mut SoftQualityMetrics,
) {
    for e in edge_list {
        soft.total_bends += e.points.len().saturating_sub(2);
        for w in e.points.windows(2) {
            let seg = Segment::new(w[0], w[1]);
            soft.total_edge_length = soft
                .total_edge_length
                .saturating_add(seg.length().max(0) as u64);

            if !matches!(e.origin, RouteOrigin::AutoStraight) && !seg.is_orthogonal() {
                hard.non_orthogonal_segments += 1;
            }

            // Check intersection against every non-endpoint node (body + label).
            for n in node_list {
                if n.id == e.effective_from || n.id == e.effective_to {
                    continue;
                }
                if seg.orthogonal_intersects_rect_interior(n.body_rect)
                    || (!n.label_rect.is_empty()
                        && seg.orthogonal_intersects_rect_interior(n.label_rect))
                {
                    hard.edge_node_intersections += 1;
                }
            }
        }
    }
}

fn audit_edge_crossings(
    edge_list: &[&EdgeRoute],
    hard: &mut HardQualityMetrics,
    soft: &mut SoftQualityMetrics,
) {
    let bboxes: Vec<Option<IntRect>> = edge_list.iter().map(|e| polyline_bbox(&e.points)).collect();
    for (i, j) in overlapping_rect_pairs(&bboxes) {
        let ea = edge_list[i];
        let eb = edge_list[j];
        if matches!(ea.origin, RouteOrigin::AutoStraight)
            || matches!(eb.origin, RouteOrigin::AutoStraight)
        {
            continue;
        }
        for wa in ea.points.windows(2) {
            let sa = Segment::new(wa[0], wa[1]);
            for wb in eb.points.windows(2) {
                let sb = Segment::new(wb[0], wb[1]);
                if sa.orthogonal_crosses(sb) {
                    soft.edge_crossings += 1;
                }
                if sa.collinear_overlaps(sb) {
                    hard.collinear_edge_overlaps += 1;
                }
            }
        }
    }
}

fn audit_soft_labels_and_summary(
    input: &QualityAuditInput<'_>,
    node_list: &[&NodeGeometry],
    edge_list: &[&EdgeRoute],
    soft: &mut SoftQualityMetrics,
) {
    let mut label_rects: Vec<Option<IntRect>> = Vec::new();
    for n in node_list {
        if !n.label_rect.is_empty() {
            label_rects.push(Some(n.label_rect));
        }
    }
    for e in edge_list {
        if let Some(lr) = e.label_rect {
            if !lr.is_empty() {
                label_rects.push(Some(lr));
            }
        }
    }
    for (i, j) in overlapping_rect_pairs(&label_rects) {
        if let (Some(ra), Some(rb)) = (label_rects[i], label_rects[j]) {
            if ra.intersects_strict(rb) {
                soft.label_overlaps += 1;
            }
        }
    }

    soft.bounds_area = input.bounds.area_u64();
    soft.aspect_ratio_permille = if input.bounds.h > 0 {
        let num = (input.bounds.w.max(0) as u64)
            .saturating_mul(1000)
            .saturating_add((input.bounds.h as u64) / 2);
        u32::try_from(num / (input.bounds.h as u64)).unwrap_or(u32::MAX)
    } else {
        0
    };
    soft.unresolved_overlaps = input
        .diagnostics
        .iter()
        .filter(|d| {
            d.code == codes::LAYOUT_EDGE_OVERLAP_UNRESOLVED
                || d.code == codes::LAYOUT_LABEL_OVERLAP_UNRESOLVED
                || d.code == codes::LAYOUT_PINNED_OVERLAP
        })
        .count();
}

#[derive(Default)]
struct EdgeLabelAuditCounts {
    body_overlaps: u32,
    header_overlaps: u32,
    annotation_overlaps: u32,
    label_overlaps: u32,
    foreign_wire_overlaps: u32,
    own_wire_non_anchor_overlaps: u32,
    missing_visible_edge_labels: u32,
    truncated_edge_labels: u32,
}

fn audit_edge_label_metrics(
    input: &QualityAuditInput<'_>,
    node_list: &[&NodeGeometry],
    edge_list: &[&EdgeRoute],
) -> EdgeLabelAuditCounts {
    let mut counts = EdgeLabelAuditCounts::default();

    for se in input.scene.edges.values() {
        if se.label_lines.is_empty() {
            continue;
        }
        let present = input.edges.get(&se.id).is_some_and(|r| {
            !r.label_lines.is_empty() && r.label_rect.is_some_and(|lr| !lr.is_empty())
        });
        if !present {
            counts.missing_visible_edge_labels =
                counts.missing_visible_edge_labels.saturating_add(1);
        }
    }

    let edge_bboxes: Vec<Option<IntRect>> =
        edge_list.iter().map(|e| polyline_bbox(&e.points)).collect();
    let mut edge_bbox_cells: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
    let mut edge_label_cells: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
    for (idx, bb_opt) in edge_bboxes.iter().enumerate() {
        if let Some(bb) = *bb_opt {
            for cx in bb.x.div_euclid(256)..=bb.right().div_euclid(256) {
                for cy in bb.y.div_euclid(256)..=bb.bottom().div_euclid(256) {
                    edge_bbox_cells.entry((cx, cy)).or_default().push(idx);
                }
            }
        }
        if let Some(lr) = edge_list[idx].label_rect.filter(|r| !r.is_empty()) {
            for cx in lr.x.div_euclid(256)..=lr.right().div_euclid(256) {
                for cy in lr.y.div_euclid(256)..=lr.bottom().div_euclid(256) {
                    edge_label_cells.entry((cx, cy)).or_default().push(idx);
                }
            }
        }
    }
    let mut seen_stamp = vec![0u32; edge_list.len()];
    let mut gen_id = 0u32;

    for (i, ea) in edge_list.iter().enumerate() {
        if ea.label_truncated {
            counts.truncated_edge_labels = counts.truncated_edge_labels.saturating_add(1);
        }
        let Some(lr) = ea.label_rect else {
            continue;
        };
        if lr.is_empty() {
            continue;
        }

        for n in node_list {
            if lr.intersects_strict(n.body_rect) {
                counts.body_overlaps = counts.body_overlaps.saturating_add(1);
            }
            if !n.label_rect.is_empty() && lr.intersects_strict(n.label_rect) {
                counts.label_overlaps = counts.label_overlaps.saturating_add(1);
            }
        }
        for c in input.containers.values() {
            if lr.intersects_strict(c.header_rect) {
                counts.header_overlaps = counts.header_overlaps.saturating_add(1);
            }
        }
        for a in input.annotations.values() {
            if !a.rect.is_empty() && lr.intersects_strict(a.rect) {
                counts.annotation_overlaps = counts.annotation_overlaps.saturating_add(1);
            }
        }

        gen_id += 1;
        for cx in lr.x.div_euclid(256)..=lr.right().div_euclid(256) {
            for cy in lr.y.div_euclid(256)..=lr.bottom().div_euclid(256) {
                if let Some(list) = edge_label_cells.get(&(cx, cy)) {
                    for &j in list {
                        if j <= i || seen_stamp[j] == gen_id {
                            continue;
                        }
                        seen_stamp[j] = gen_id;
                        if let Some(lr_b) = edge_list[j].label_rect {
                            if !lr_b.is_empty() && lr.intersects_strict(lr_b) {
                                counts.label_overlaps = counts.label_overlaps.saturating_add(1);
                            }
                        }
                    }
                }
            }
        }

        // Own wire non-anchor segments intersecting `lr`.
        let has_manual_offset = input
            .scene
            .edges
            .get(&ea.id)
            .is_some_and(|se| se.ov.label_offset.is_some());
        let mut own_hits = 0u32;
        for w in ea.points.windows(2) {
            let seg = Segment::new(w[0], w[1]);
            if seg.orthogonal_intersects_rect_interior(lr) {
                own_hits = own_hits.saturating_add(1);
            }
        }
        if has_manual_offset && own_hits > 0 {
            own_hits -= 1;
        }
        counts.own_wire_non_anchor_overlaps =
            counts.own_wire_non_anchor_overlaps.saturating_add(own_hits);

        // Foreign wire segments intersecting `lr`.
        gen_id += 1;
        for cx in lr.x.div_euclid(256)..=lr.right().div_euclid(256) {
            for cy in lr.y.div_euclid(256)..=lr.bottom().div_euclid(256) {
                if let Some(list) = edge_bbox_cells.get(&(cx, cy)) {
                    for &j in list {
                        if j == i || seen_stamp[j] == gen_id {
                            continue;
                        }
                        seen_stamp[j] = gen_id;
                        let Some(bb) = edge_bboxes[j] else {
                            continue;
                        };
                        if !bb.intersects_inclusive(lr) {
                            continue;
                        }
                        for w in edge_list[j].points.windows(2) {
                            let seg = Segment::new(w[0], w[1]);
                            if seg.orthogonal_intersects_rect_interior(lr) {
                                counts.foreign_wire_overlaps =
                                    counts.foreign_wire_overlaps.saturating_add(1);
                            }
                        }
                    }
                }
            }
        }
    }

    counts
}

fn polyline_bbox(points: &[crate::geometry::IntPoint]) -> Option<IntRect> {
    let first = *points.first()?;
    let mut min_x = first.x;
    let mut max_x = first.x;
    let mut min_y = first.y;
    let mut max_y = first.y;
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
