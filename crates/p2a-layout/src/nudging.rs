//! P8.2: Post-routing collinear segment nudging (parallel track separation).
//!
//! Separates collinear overlapping segments belonging to distinct auto-routed edges
//! onto parallel tracks while keeping every segment orthogonal and obstacle-free.

use std::collections::BTreeMap;

use p2a_schema::ValidationIssue;

use crate::codes;
use crate::geometry::{simplify_orthogonal_polyline, IntPoint, Segment};
use crate::result::{EdgeRoute, NodeGeometry, RouteOrigin};

pub fn nudge_collinear_edges(
    edges: &mut BTreeMap<String, EdgeRoute>,
    nodes: &BTreeMap<String, NodeGeometry>,
    track_spacing: i32,
    diagnostics: &mut Vec<ValidationIssue>,
) -> usize {
    let mut total_nudged = 0usize;
    let step = track_spacing.max(4);
    let candidate_offsets = [
        step,
        -step,
        step * 2,
        -step * 2,
        step / 2,
        -(step / 2),
        2,
        -2,
    ];

    // Up to 4 deterministic passes resolving collinear overlapping segments.
    for _pass in 0..4 {
        let mut changed = false;
        let edge_ids: Vec<String> = edges.keys().cloned().collect();

        for i in 0..edge_ids.len() {
            for j in (i + 1)..edge_ids.len() {
                let id_a = &edge_ids[i];
                let id_b = &edge_ids[j];

                let (origin_a, origin_b) = match (edges.get(id_a), edges.get(id_b)) {
                    (Some(a), Some(b)) => (a.origin, b.origin),
                    _ => continue,
                };
                if matches!(origin_a, RouteOrigin::AutoStraight)
                    || matches!(origin_b, RouteOrigin::AutoStraight)
                {
                    continue;
                }

                // Prefer nudging an auto-routed edge (never mutate user-pinned waypoints).
                let target_id = if !matches!(origin_b, RouteOrigin::PinnedWaypoints) {
                    id_b.clone()
                } else if !matches!(origin_a, RouteOrigin::PinnedWaypoints) {
                    id_a.clone()
                } else {
                    continue;
                };
                let other_id = if target_id == *id_b {
                    id_a.clone()
                } else {
                    id_b.clone()
                };

                let overlapping_seg_idx = match (edges.get(&target_id), edges.get(&other_id)) {
                    (Some(te), Some(oe)) => {
                        find_first_collinear_overlap_seg(&te.points, &oe.points)
                    }
                    _ => None,
                };

                let Some(seg_idx) = overlapping_seg_idx else {
                    continue;
                };

                // Try shifting segment `seg_idx` perpendicularly onto a clean parallel track.
                let original = match edges.get(&target_id) {
                    Some(e) => e.clone(),
                    None => continue,
                };

                let mut resolved = false;
                for &delta in &candidate_offsets {
                    if let Some(mut cand_pts) =
                        shift_segment_perpendicular(&original.points, seg_idx, delta)
                    {
                        cand_pts = simplify_orthogonal_polyline(cand_pts);
                        if !is_valid_nudged_route(&cand_pts, &original, &target_id, edges, nodes) {
                            continue;
                        }
                        if let Some(slot) = edges.get_mut(&target_id) {
                            slot.points = cand_pts;
                        }
                        total_nudged += 1;
                        changed = true;
                        resolved = true;
                        break;
                    }
                }
                let _ = resolved;
            }
        }
        if !changed {
            break;
        }
    }

    // Report any remaining unresolved collinear overlap cleanly.
    let edge_ids: Vec<String> = edges.keys().cloned().collect();
    for i in 0..edge_ids.len() {
        for j in (i + 1)..edge_ids.len() {
            let (Some(ea), Some(eb)) = (edges.get(&edge_ids[i]), edges.get(&edge_ids[j])) else {
                continue;
            };
            if matches!(ea.origin, RouteOrigin::AutoStraight)
                || matches!(eb.origin, RouteOrigin::AutoStraight)
            {
                continue;
            }
            if find_first_collinear_overlap_seg(&ea.points, &eb.points).is_some() {
                diagnostics.push(ValidationIssue::warning(
                    codes::LAYOUT_EDGE_OVERLAP_UNRESOLVED,
                    format!("topology.edges.{}", ea.id),
                    format!(
                        "edges '{}' and '{}' still share a collinear segment after nudging",
                        ea.id, eb.id
                    ),
                ));
            }
        }
    }

    total_nudged
}

fn find_first_collinear_overlap_seg(a: &[IntPoint], b: &[IntPoint]) -> Option<usize> {
    for (idx, wa) in a.windows(2).enumerate() {
        let sa = Segment::new(wa[0], wa[1]);
        for wb in b.windows(2) {
            let sb = Segment::new(wb[0], wb[1]);
            if sa.collinear_overlaps(sb) {
                return Some(idx);
            }
        }
    }
    None
}

/// Shifts segment `seg_idx` (`points[seg_idx] -> points[seg_idx + 1]`) perpendicularly by `delta`,
/// inserting clean orthogonal jogs at port endpoints if needed so port points stay exact!
fn shift_segment_perpendicular(
    points: &[IntPoint],
    seg_idx: usize,
    delta: i32,
) -> Option<Vec<IntPoint>> {
    if seg_idx + 1 >= points.len() {
        return None;
    }
    let a = points[seg_idx];
    let b = points[seg_idx + 1];
    let seg = Segment::new(a, b);
    if !seg.is_horizontal() && !seg.is_vertical() {
        return None;
    }

    let mut out = points.to_vec();
    let is_first = seg_idx == 0;
    let is_last = seg_idx + 2 == points.len();

    if seg.is_horizontal() {
        let ny = a.y.saturating_add(delta);
        if is_first && is_last {
            // Single horizontal segment between two ports: introduce a short Z-jog in the middle.
            let mid_x = (a.x + b.x) / 2;
            let jog_start = a.x + (mid_x - a.x) / 2;
            let jog_end = b.x - (b.x - mid_x) / 2;
            if jog_start == a.x || jog_end == b.x {
                return None;
            }
            return Some(vec![
                a,
                IntPoint::new(jog_start, a.y),
                IntPoint::new(jog_start, ny),
                IntPoint::new(jog_end, ny),
                IntPoint::new(jog_end, b.y),
                b,
            ]);
        } else if is_first {
            // Keep port `a` fixed; jog at midpoint then move `b.y`.
            let mx = (a.x + b.x) / 2;
            out[1].y = ny;
            out.insert(1, IntPoint::new(mx, ny));
            out.insert(1, IntPoint::new(mx, a.y));
        } else if is_last {
            // Keep port `b` fixed; move `a.y` then jog back to `b`.
            let mx = (a.x + b.x) / 2;
            out[seg_idx].y = ny;
            out.insert(seg_idx + 1, IntPoint::new(mx, b.y));
            out.insert(seg_idx + 1, IntPoint::new(mx, ny));
        } else {
            out[seg_idx].y = ny;
            out[seg_idx + 1].y = ny;
        }
    } else {
        let nx = a.x.saturating_add(delta);
        if is_first && is_last {
            let mid_y = (a.y + b.y) / 2;
            let jog_start = a.y + (mid_y - a.y) / 2;
            let jog_end = b.y - (b.y - mid_y) / 2;
            if jog_start == a.y || jog_end == b.y {
                return None;
            }
            return Some(vec![
                a,
                IntPoint::new(a.x, jog_start),
                IntPoint::new(nx, jog_start),
                IntPoint::new(nx, jog_end),
                IntPoint::new(b.x, jog_end),
                b,
            ]);
        } else if is_first {
            let my = (a.y + b.y) / 2;
            out[1].x = nx;
            out.insert(1, IntPoint::new(nx, my));
            out.insert(1, IntPoint::new(a.x, my));
        } else if is_last {
            let my = (a.y + b.y) / 2;
            out[seg_idx].x = nx;
            out.insert(seg_idx + 1, IntPoint::new(b.x, my));
            out.insert(seg_idx + 1, IntPoint::new(nx, my));
        } else {
            out[seg_idx].x = nx;
            out[seg_idx + 1].x = nx;
        }
    }

    Some(out)
}

fn is_valid_nudged_route(
    cand: &[IntPoint],
    original: &EdgeRoute,
    self_id: &str,
    all_edges: &BTreeMap<String, EdgeRoute>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> bool {
    // Must stay 100% orthogonal and never hit any unrelated node body/label.
    for w in cand.windows(2) {
        let seg = Segment::new(w[0], w[1]);
        if !seg.is_orthogonal() {
            return false;
        }
        for n in nodes.values() {
            if n.id == original.effective_from || n.id == original.effective_to {
                continue;
            }
            if seg.orthogonal_intersects_rect_interior(n.body_rect)
                || (!n.label_rect.is_empty()
                    && seg.orthogonal_intersects_rect_interior(n.label_rect))
            {
                return false;
            }
        }
    }

    // Must strictly reduce total collinear overlap count against all other edges.
    let before = count_collinear_overlaps_against_others(&original.points, self_id, all_edges);
    let after = count_collinear_overlaps_against_others(cand, self_id, all_edges);
    after < before
}

fn count_collinear_overlaps_against_others(
    pts: &[IntPoint],
    self_id: &str,
    all_edges: &BTreeMap<String, EdgeRoute>,
) -> usize {
    let mut count = 0usize;
    for (oid, oe) in all_edges {
        if oid == self_id || matches!(oe.origin, RouteOrigin::AutoStraight) {
            continue;
        }
        for wa in pts.windows(2) {
            let sa = Segment::new(wa[0], wa[1]);
            for wb in oe.points.windows(2) {
                let sb = Segment::new(wb[0], wb[1]);
                if sa.collinear_overlaps(sb) {
                    count += 1;
                }
            }
        }
    }
    count
}
