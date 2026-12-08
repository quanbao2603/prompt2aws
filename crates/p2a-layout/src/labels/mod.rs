//! P9.1: Annotation placement (before routing) and bounded lexicographic edge-label placement.

mod edge_labels;
mod spatial;

use std::collections::BTreeMap;

use p2a_schema::ValidationIssue;

use crate::codes;
use crate::error::LayoutError;
use crate::geometry::IntRect;
use crate::limits::{CancelGuard, LayoutLimits};
use crate::result::{AnnotationGeometry, ContainerGeometry, EdgeRoute, NodeGeometry};
use crate::scene::Scene;

#[derive(Debug, Clone, Copy, Default)]
pub struct LabelPlacementSummary {
    pub checks: u64,
    pub budget_exhausted: bool,
}

/// Finalizes annotation bounding rectangles before routing so wires avoid annotations.
pub fn place_annotations(
    scene: &Scene,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
    limits: &LayoutLimits,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Result<BTreeMap<String, AnnotationGeometry>, LayoutError> {
    let mut occupied = collect_initial_occupied(containers, nodes);
    let mut annotations: BTreeMap<String, AnnotationGeometry> = BTreeMap::new();
    let mut page_cursor_y = containers
        .values()
        .map(|c| c.outer_rect.bottom())
        .chain(nodes.values().map(|n| n.total_bounds().bottom()))
        .max()
        .unwrap_or(scene.metrics.page_margin)
        .saturating_add(scene.metrics.component_gap);

    for (aid, sa) in &scene.annotations {
        let rect = if sa.ov.pinned {
            if let (Some(px), Some(py)) = (sa.ov.x, sa.ov.y) {
                let r = IntRect::new_checked(px, py, sa.size.w, sa.size.h, limits.coord_bound)?;
                let outside_parent = sa
                    .parent
                    .as_ref()
                    .and_then(|pid| containers.get(pid))
                    .is_some_and(|cg| !cg.outer_rect.contains_rect(r));
                let overlaps_occupied = occupied.iter().any(|o| o.intersects_strict(r));
                if outside_parent || overlaps_occupied {
                    diagnostics.push(ValidationIssue::warning(
                        codes::LAYOUT_INFEASIBLE_MANUAL_PIN,
                        format!("layout_overrides.annotations.{aid}"),
                        format!(
                            "pinned annotation '{aid}' overlaps or exits parent; pin preserved"
                        ),
                    ));
                }
                r
            } else {
                place_annotation_auto(sa, containers, nodes, &occupied, &mut page_cursor_y, limits)?
            }
        } else {
            place_annotation_auto(sa, containers, nodes, &occupied, &mut page_cursor_y, limits)?
        };
        occupied.push(rect);
        annotations.insert(
            aid.clone(),
            AnnotationGeometry {
                id: sa.id.clone(),
                parent: sa.parent.clone(),
                attach_to: sa.attach_to.clone(),
                rect,
                lines: sa.lines.clone(),
                pinned: sa.ov.pinned,
            },
        );
    }
    Ok(annotations)
}

/// Request bundle for [`place_edge_labels`].
pub struct EdgeLabelRequest<'a> {
    pub scene: &'a Scene,
    pub containers: &'a BTreeMap<String, ContainerGeometry>,
    pub nodes: &'a BTreeMap<String, NodeGeometry>,
    pub annotations: &'a BTreeMap<String, AnnotationGeometry>,
    pub limits: &'a LayoutLimits,
    pub cancel: &'a CancelGuard<'a>,
}

/// Places bounded edge label chips after routing and nudging.
pub fn place_edge_labels(
    req: &EdgeLabelRequest<'_>,
    edges: &mut BTreeMap<String, EdgeRoute>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Result<LabelPlacementSummary, LayoutError> {
    edge_labels::place_edge_labels_bounded(req, edges, diagnostics)
}

fn collect_initial_occupied(
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> Vec<IntRect> {
    let mut occupied: Vec<IntRect> = Vec::new();
    for n in nodes.values() {
        occupied.push(n.body_rect);
        if !n.label_rect.is_empty() {
            occupied.push(n.label_rect);
        }
    }
    for c in containers.values() {
        occupied.push(c.header_rect);
    }
    occupied
}

fn place_annotation_auto(
    sa: &crate::scene::SceneAnnotation,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
    occupied: &[IntRect],
    page_cursor_y: &mut i32,
    limits: &LayoutLimits,
) -> Result<IntRect, LayoutError> {
    let gap = 12;
    let parent_bounds = sa
        .parent
        .as_ref()
        .and_then(|pid| containers.get(pid))
        .map(|cg| cg.content_rect);

    if let Some(target_id) = &sa.attach_to {
        let target_rect = nodes
            .get(target_id)
            .map(|n| n.total_bounds())
            .or_else(|| containers.get(target_id).map(|c| c.outer_rect));
        if let Some(tr) = target_rect {
            let candidates = [
                IntRect::new(tr.right() + gap, tr.y, sa.size.w, sa.size.h),
                IntRect::new(tr.x, tr.y - sa.size.h - gap, sa.size.w, sa.size.h),
                IntRect::new(tr.x, tr.bottom() + gap, sa.size.w, sa.size.h),
                IntRect::new(tr.x - sa.size.w - gap, tr.y, sa.size.w, sa.size.h),
            ];
            for cand in candidates {
                let inside_parent = parent_bounds.is_none_or(|pb| pb.contains_rect(cand));
                let free = !occupied.iter().any(|r| r.intersects_strict(cand));
                if inside_parent && free {
                    return IntRect::new_checked(
                        cand.x,
                        cand.y,
                        cand.w,
                        cand.h,
                        limits.coord_bound,
                    );
                }
            }
        }
    }

    if let Some(pb) = parent_bounds {
        let x = pb.x;
        let y = pb.bottom().saturating_sub(sa.size.h).max(pb.y);
        return IntRect::new_checked(x, y, sa.size.w, sa.size.h, limits.coord_bound);
    }

    let rect = IntRect::new_checked(24, *page_cursor_y, sa.size.w, sa.size.h, limits.coord_bound)?;
    *page_cursor_y = rect.bottom().saturating_add(16);
    Ok(rect)
}
