//! Bounded lexicographic edge-label placement with deterministic spatial bucketing.

use std::collections::BTreeMap;

use p2a_schema::ValidationIssue;

use crate::codes;
use crate::error::LayoutError;
use crate::geometry::{IntPoint, IntRect, Segment};
use crate::limits::CancelGuard;
use crate::result::EdgeRoute;

use super::spatial::{SpatialBuckets, BUCKET_SIZE};
use super::{EdgeLabelRequest, LabelPlacementSummary};

const MAX_SEGMENTS_PER_EDGE: usize = 12;
const CANDIDATE_FRACTIONS: [i32; 5] = [50, 35, 65, 25, 75];
const MAX_LABEL_SEARCH_CHECKS: u64 = 1_000_000;
const CANCEL_CHECK_INTERVAL: u64 = 256;
const LABEL_CHIP_PAD: i32 = 6;
const LABEL_PROXIMITY_PAD: i32 = 6;
const VERTICAL_SEGMENT_PENALTY: i64 = 48;
const EARLY_TRUNK_PENALTY: i64 = 18;

fn is_horiz_dom(seg: Segment) -> bool {
    (seg.b.x - seg.a.x).abs() >= (seg.b.y - seg.a.y).abs()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct LabelScore {
    hard_body_header_hits: u32,
    label_annotation_hits: u32,
    wire_hits: u32,
    label_proximity_hits: u32,
    unrelated_corridor_hits: u32,
    route_distance_penalty: i64,
    bend_rank: u32,
}

struct SearchBudget<'a> {
    checks: u64,
    max_checks: u64,
    exhausted: bool,
    cancel: &'a CancelGuard<'a>,
}

impl<'a> SearchBudget<'a> {
    fn new(cancel: &'a CancelGuard<'a>) -> Self {
        Self {
            checks: 0,
            max_checks: MAX_LABEL_SEARCH_CHECKS,
            exhausted: false,
            cancel,
        }
    }

    fn tick(&mut self) -> Result<bool, LayoutError> {
        if self.checks >= self.max_checks {
            self.exhausted = true;
            return Ok(false);
        }
        self.checks += 1;
        if self.checks.is_multiple_of(CANCEL_CHECK_INTERVAL) {
            self.cancel.check()?;
        }
        Ok(true)
    }
}

pub(super) fn place_edge_labels_bounded(
    req: &EdgeLabelRequest<'_>,
    edges: &mut BTreeMap<String, EdgeRoute>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> Result<LabelPlacementSummary, LayoutError> {
    let mut buckets = SpatialBuckets::build(req.containers, req.nodes, req.annotations, edges);
    let mut budget = SearchBudget::new(req.cancel);
    let edge_keys: Vec<String> = edges.keys().cloned().collect();

    for (edge_idx, eid) in edge_keys.iter().enumerate() {
        req.cancel.check()?;
        let Some(se) = req.scene.edges.get(eid) else {
            continue;
        };
        if se.label_lines.is_empty() || se.label_size.w <= 0 || se.label_size.h <= 0 {
            continue;
        }
        let points = match edges.get(eid) {
            Some(r) => r.points.clone(),
            None => continue,
        };
        let lw = se.label_size.w;
        let lh = se.label_size.h;
        let offset = se.ov.label_offset.unwrap_or(IntPoint::ZERO);
        let default_rect = fallback_midpoint_rect(&points, lw, lh, offset, req.limits.coord_bound)?;

        if budget.exhausted {
            buckets.insert_placed_edge_label(default_rect, LABEL_PROXIMITY_PAD);
            if let Some(route) = edges.get_mut(eid) {
                route.label_rect = Some(default_rect);
            }
            continue;
        }

        let candidates = build_edge_candidates(&points, lw, lh, offset, req.limits.coord_bound)?;
        let mut best_rect = default_rect;
        let mut best_score: Option<LabelScore> = None;

        for cand in candidates {
            let Some(score) = score_candidate(
                &cand,
                edge_idx,
                &se.effective_from,
                &se.effective_to,
                &mut buckets,
                &mut budget,
            )?
            else {
                break;
            };
            if best_score.is_none_or(|b| score < b) {
                best_score = Some(score);
                best_rect = cand.rect;
                if score.hard_body_header_hits == 0
                    && score.label_annotation_hits == 0
                    && score.wire_hits == 0
                    && score.label_proximity_hits == 0
                    && score.unrelated_corridor_hits == 0
                    && score.route_distance_penalty == 0
                {
                    break;
                }
            }
        }

        if let Some(score) = best_score {
            if score.hard_body_header_hits > 0 || score.label_annotation_hits > 0 {
                diagnostics.push(ValidationIssue::warning(
                    codes::LAYOUT_LABEL_OVERLAP_UNRESOLVED,
                    format!("topology.edges.{eid}.label"),
                    format!("edge '{eid}' label could not find a completely free position"),
                ));
            }
        }

        buckets.insert_placed_edge_label(best_rect, LABEL_PROXIMITY_PAD);
        if let Some(route) = edges.get_mut(eid) {
            route.label_rect = Some(best_rect);
        }
    }

    if budget.exhausted {
        diagnostics.push(ValidationIssue::warning(
            codes::LAYOUT_LABEL_SEARCH_BUDGET_EXHAUSTED,
            "topology.edges",
            format!(
                "edge label collision search reached {} check budget; retained best-so-far labels",
                MAX_LABEL_SEARCH_CHECKS
            ),
        ));
    }

    Ok(LabelPlacementSummary {
        checks: budget.checks,
        budget_exhausted: budget.exhausted,
    })
}

struct EdgeLabelCandidate {
    rect: IntRect,
    anchor_seg_idx: usize,
    route_distance_penalty: i64,
    bend_rank: u32,
}

fn build_edge_candidates(
    points: &[IntPoint],
    lw: i32,
    lh: i32,
    offset: IntPoint,
    coord_bound: i32,
) -> Result<Vec<EdgeLabelCandidate>, LayoutError> {
    if points.len() < 2 {
        let p = points.first().copied().unwrap_or(IntPoint::ZERO);
        let r = IntRect::new(p.x - lw / 2, p.y - lh - LABEL_CHIP_PAD, lw, lh).translate_checked(
            offset.x,
            offset.y,
            coord_bound,
        )?;
        return Ok(vec![EdgeLabelCandidate {
            rect: r,
            anchor_seg_idx: 0,
            route_distance_penalty: 0,
            bend_rank: 0,
        }]);
    }

    let mut segs: Vec<(usize, Segment)> = points
        .windows(2)
        .enumerate()
        .map(|(i, w)| (i, Segment::new(w[0], w[1])))
        .collect();
    segs.sort_by(|(ia, sa), (ib, sb)| sb.length().cmp(&sa.length()).then_with(|| ia.cmp(ib)));
    segs.truncate(MAX_SEGMENTS_PER_EDGE);

    let first_pt = points[0];
    let last_pt = points[points.len() - 1];
    let last_seg_idx = points.len().saturating_sub(2);
    let has_usable_horiz = segs
        .iter()
        .any(|(_, s)| is_horiz_dom(*s) && s.length() >= i64::from(lw) + 24);
    let longest_len = segs.first().map_or(0, |(_, s)| s.length());
    let mut candidates = Vec::with_capacity(segs.len() * 10);

    for (seg_rank, (seg_idx, seg)) in segs.into_iter().enumerate() {
        let seg_len = seg.length();
        let horiz_dom = is_horiz_dom(seg);
        let seg_len_pen = if seg_idx == last_seg_idx && horiz_dom && seg_len >= i64::from(lw) + 24 {
            0
        } else {
            longest_len.saturating_sub(seg_len) / 4
        };
        let chip_along = if horiz_dom { lw } else { lh };
        let arrow_zone = i64::from(chip_along / 2 + 12).min(seg_len / 2);

        for (frac_idx, &pct) in CANDIDATE_FRACTIONS.iter().enumerate() {
            let px = seg.a.x.saturating_add(
                i32::try_from((i64::from(seg.b.x - seg.a.x) * i64::from(pct)) / 100).unwrap_or(0),
            );
            let py = seg.a.y.saturating_add(
                i32::try_from((i64::from(seg.b.y - seg.a.y) * i64::from(pct)) / 100).unwrap_or(0),
            );
            let pt = IntPoint::new(px, py);

            let mut dist_pen = i64::from((pct - 50).abs()) * 2 + seg_len_pen;
            if has_usable_horiz && !horiz_dom {
                dist_pen = dist_pen.saturating_add(VERTICAL_SEGMENT_PENALTY);
            }
            if seg_idx == 0 && points.len() >= 4 && has_usable_horiz {
                dist_pen = dist_pen.saturating_add(EARLY_TRUNK_PENALTY);
            }
            if seg_idx == 0 {
                let d0 = pt.manhattan_distance(first_pt);
                if d0 < arrow_zone {
                    dist_pen = dist_pen.saturating_add((arrow_zone - d0) * 10);
                }
            }
            if seg_idx == last_seg_idx {
                let d1 = pt.manhattan_distance(last_pt);
                if d1 < arrow_zone {
                    dist_pen = dist_pen.saturating_add((arrow_zone - d1) * 10);
                }
            }

            let base_rects = if seg.is_degenerate() || horiz_dom {
                [
                    IntRect::new(px - lw / 2, py - lh - LABEL_CHIP_PAD, lw, lh),
                    IntRect::new(px - lw / 2, py + LABEL_CHIP_PAD, lw, lh),
                ]
            } else {
                [
                    IntRect::new(px + LABEL_CHIP_PAD, py - lh / 2, lw, lh),
                    IntRect::new(px - lw - LABEL_CHIP_PAD, py - lh / 2, lw, lh),
                ]
            };

            for (side_idx, base) in base_rects.into_iter().enumerate() {
                let rect = base.translate_checked(offset.x, offset.y, coord_bound)?;
                let bend_rank = u32::try_from(seg_rank * 16 + frac_idx * 2 + side_idx).unwrap_or(0);
                candidates.push(EdgeLabelCandidate {
                    rect,
                    anchor_seg_idx: seg_idx,
                    route_distance_penalty: dist_pen,
                    bend_rank,
                });
            }
        }
    }

    Ok(candidates)
}

fn fallback_midpoint_rect(
    points: &[IntPoint],
    lw: i32,
    lh: i32,
    offset: IntPoint,
    coord_bound: i32,
) -> Result<IntRect, LayoutError> {
    let seg = points
        .windows(2)
        .map(|w| Segment::new(w[0], w[1]))
        .max_by_key(|s| s.length())
        .unwrap_or_else(|| {
            let p = points.first().copied().unwrap_or(IntPoint::ZERO);
            Segment::new(p, p)
        });
    let mx = (seg.a.x + seg.b.x) / 2;
    let my = (seg.a.y + seg.b.y) / 2;
    let horiz_dom = is_horiz_dom(seg);
    let base = if horiz_dom || seg.is_degenerate() {
        IntRect::new(mx - lw / 2, my - lh - LABEL_CHIP_PAD, lw, lh)
    } else {
        IntRect::new(mx + LABEL_CHIP_PAD, my - lh / 2, lw, lh)
    };
    base.translate_checked(offset.x, offset.y, coord_bound)
}

fn score_candidate(
    cand: &EdgeLabelCandidate,
    cur_edge_idx: usize,
    cur_from: &str,
    cur_to: &str,
    buckets: &mut SpatialBuckets,
    budget: &mut SearchBudget<'_>,
) -> Result<Option<LabelScore>, LayoutError> {
    if !budget.tick()? {
        return Ok(None);
    }
    let gen_id = buckets.next_gen();
    let r = cand.rect;
    let bx0 = r.x.div_euclid(BUCKET_SIZE);
    let bx1 = r.right().div_euclid(BUCKET_SIZE);
    let by0 = r.y.div_euclid(BUCKET_SIZE);
    let by1 = r.bottom().div_euclid(BUCKET_SIZE);

    let mut hard_hits = 0u32;
    let mut label_hits = 0u32;
    let mut wire_hits = 0u32;
    let mut label_proximity_hits = 0u32;
    let mut unrelated_corridor_hits = 0u32;

    for bx in bx0..=bx1 {
        for by in by0..=by1 {
            if let Some(indices) = buckets.hard_cells.get(&(bx, by)) {
                for &idx in indices {
                    if buckets.hard_stamp[idx] == gen_id {
                        continue;
                    }
                    buckets.hard_stamp[idx] = gen_id;
                    if !budget.tick()? {
                        return Ok(None);
                    }
                    if buckets.hard_rects[idx].intersects_strict(r) {
                        hard_hits += 1;
                    }
                }
            }
            if let Some(indices) = buckets.label_cells.get(&(bx, by)) {
                for &idx in indices {
                    if buckets.label_stamp[idx] == gen_id {
                        continue;
                    }
                    buckets.label_stamp[idx] = gen_id;
                    if !budget.tick()? {
                        return Ok(None);
                    }
                    if buckets.label_rects[idx].intersects_strict(r) {
                        label_hits += 1;
                    }
                }
            }
            if let Some(indices) = buckets.placed_edge_label_cells.get(&(bx, by)) {
                for &idx in indices {
                    if buckets.placed_edge_label_stamp[idx] == gen_id {
                        continue;
                    }
                    buckets.placed_edge_label_stamp[idx] = gen_id;
                    if !budget.tick()? {
                        return Ok(None);
                    }
                    if buckets.placed_edge_label_rects[idx].intersects_strict(r) {
                        label_proximity_hits += 1;
                    }
                }
            }
            if let Some(indices) = buckets.wire_cells.get(&(bx, by)) {
                for &idx in indices {
                    if buckets.wire_stamp[idx] == gen_id {
                        continue;
                    }
                    buckets.wire_stamp[idx] = gen_id;
                    let ws = &buckets.wire_segs[idx];
                    if ws.edge_idx == cur_edge_idx && ws.seg_idx == cand.anchor_seg_idx {
                        continue;
                    }
                    if !budget.tick()? {
                        return Ok(None);
                    }
                    if ws.seg.orthogonal_intersects_rect_interior(r) {
                        wire_hits += 1;
                    }
                }
            }
            if let Some(indices) = buckets.corridor_cells.get(&(bx, by)) {
                for &idx in indices {
                    if buckets.corridor_stamp[idx] == gen_id {
                        continue;
                    }
                    buckets.corridor_stamp[idx] = gen_id;
                    let c = &buckets.corridors[idx];
                    if c.from_id == cur_from
                        || c.from_id == cur_to
                        || c.to_id == cur_from
                        || c.to_id == cur_to
                    {
                        continue;
                    }
                    if !budget.tick()? {
                        return Ok(None);
                    }
                    if c.rect.intersects_strict(r) {
                        unrelated_corridor_hits += 1;
                    }
                }
            }
        }
    }

    Ok(Some(LabelScore {
        hard_body_header_hits: hard_hits,
        label_annotation_hits: label_hits,
        wire_hits,
        label_proximity_hits,
        unrelated_corridor_hits,
        route_distance_penalty: cand.route_distance_penalty,
        bend_rank: cand.bend_rank,
    }))
}
