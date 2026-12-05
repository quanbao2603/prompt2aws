//! P9.1: First-free edge label placement (with `label_offset`) and annotation placement.

use std::collections::BTreeMap;

use p2a_schema::ValidationIssue;

use crate::codes;
use crate::error::LayoutError;
use crate::geometry::{IntPoint, IntRect, Segment};
use crate::limits::LayoutLimits;
use crate::result::{AnnotationGeometry, ContainerGeometry, EdgeRoute, NodeGeometry};
use crate::scene::Scene;

pub fn place_labels_and_annotations(
    scene: &Scene,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
    edges: &mut BTreeMap<String, EdgeRoute>,
    limits: &LayoutLimits,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Result<BTreeMap<String, AnnotationGeometry>, LayoutError> {
    let mut occupied = collect_initial_occupied(containers, nodes);
    let annotations = place_annotations(scene, containers, nodes, &mut occupied, limits)?;
    place_edge_labels(scene, edges, &mut occupied, limits, diagnostics)?;
    Ok(annotations)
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

fn place_annotations(
    scene: &Scene,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
    occupied: &mut Vec<IntRect>,
    limits: &LayoutLimits,
) -> Result<BTreeMap<String, AnnotationGeometry>, LayoutError> {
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
                IntRect::new_checked(px, py, sa.size.w, sa.size.h, limits.coord_bound)?
            } else {
                place_annotation_auto(sa, containers, nodes, occupied, &mut page_cursor_y, limits)?
            }
        } else {
            place_annotation_auto(sa, containers, nodes, occupied, &mut page_cursor_y, limits)?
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

fn place_edge_labels(
    scene: &Scene,
    edges: &mut BTreeMap<String, EdgeRoute>,
    occupied: &mut Vec<IntRect>,
    limits: &LayoutLimits,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Result<(), LayoutError> {
    for (eid, route) in edges.iter_mut() {
        let Some(se) = scene.edges.get(eid) else {
            continue;
        };
        if se.label_lines.is_empty() || se.label_size.w == 0 || se.label_size.h == 0 {
            continue;
        }
        let Some(longest) = longest_segment(&route.points) else {
            continue;
        };
        let mid = IntPoint::new(
            (longest.a.x + longest.b.x) / 2,
            (longest.a.y + longest.b.y) / 2,
        );
        let offset = se.ov.label_offset.unwrap_or(IntPoint::ZERO);
        let lw = se.label_size.w;
        let lh = se.label_size.h;
        let pad = 6;

        let candidates = [
            // Centered above
            IntRect::new(mid.x - lw / 2, mid.y - lh - pad, lw, lh),
            // Centered below
            IntRect::new(mid.x - lw / 2, mid.y + pad, lw, lh),
            // Right of segment
            IntRect::new(mid.x + pad, mid.y - lh / 2, lw, lh),
            // Left of segment
            IntRect::new(mid.x - lw - pad, mid.y - lh / 2, lw, lh),
            // Quarter-points along segment
            IntRect::new(
                (longest.a.x + mid.x) / 2 - lw / 2,
                (longest.a.y + mid.y) / 2 - lh - pad,
                lw,
                lh,
            ),
            IntRect::new(
                (longest.b.x + mid.x) / 2 - lw / 2,
                (longest.b.y + mid.y) / 2 + pad,
                lw,
                lh,
            ),
        ];

        let mut best_rect = candidates[0];
        let mut best_overlaps = usize::MAX;

        for cand in candidates {
            let shifted = cand.translate_checked(offset.x, offset.y, limits.coord_bound)?;
            let overlaps = occupied
                .iter()
                .filter(|r| r.intersects_strict(shifted))
                .count();
            if overlaps < best_overlaps {
                best_overlaps = overlaps;
                best_rect = shifted;
                if overlaps == 0 {
                    break;
                }
            }
        }

        if best_overlaps > 0 {
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_LABEL_OVERLAP_UNRESOLVED,
                format!("topology.edges.{eid}.label"),
                format!("edge '{eid}' label could not find a completely free position"),
            ));
        }
        occupied.push(best_rect);
        route.label_rect = Some(best_rect);
    }
    Ok(())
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

fn longest_segment(points: &[IntPoint]) -> Option<Segment> {
    points
        .windows(2)
        .map(|w| Segment::new(w[0], w[1]))
        .max_by_key(|s| s.length())
}
