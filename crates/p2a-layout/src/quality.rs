//! P9.2: Pure integer hard-invariant & soft-metric quality auditor.

use std::collections::BTreeMap;

use p2a_schema::ValidationIssue;

use crate::codes;
use crate::geometry::{IntRect, Segment};
use crate::limits::LayoutLimits;
use crate::result::{
    AnnotationGeometry, ContainerGeometry, EdgeRoute, HardQualityMetrics, LayoutQualityMetrics,
    NodeGeometry, RouteOrigin, SoftQualityMetrics,
};

/// Input snapshot audited by [`compute_quality_metrics`].
#[derive(Debug)]
pub struct QualityAuditInput<'a> {
    pub bounds: IntRect,
    pub containers: &'a BTreeMap<String, ContainerGeometry>,
    pub nodes: &'a BTreeMap<String, NodeGeometry>,
    pub edges: &'a BTreeMap<String, EdgeRoute>,
    pub annotations: &'a BTreeMap<String, AnnotationGeometry>,
    pub diagnostics: &'a [ValidationIssue],
    pub fallback_routes: usize,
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

    LayoutQualityMetrics { hard, soft }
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
    for i in 0..edge_list.len() {
        for j in (i + 1)..edge_list.len() {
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
}

fn audit_soft_labels_and_summary(
    input: &QualityAuditInput<'_>,
    node_list: &[&NodeGeometry],
    edge_list: &[&EdgeRoute],
    soft: &mut SoftQualityMetrics,
) {
    let mut label_rects: Vec<IntRect> = Vec::new();
    for n in node_list {
        if !n.label_rect.is_empty() {
            label_rects.push(n.label_rect);
        }
    }
    for e in edge_list {
        if let Some(lr) = e.label_rect {
            label_rects.push(lr);
        }
    }
    for i in 0..label_rects.len() {
        for j in (i + 1)..label_rects.len() {
            if label_rects[i].intersects_strict(label_rects[j]) {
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
