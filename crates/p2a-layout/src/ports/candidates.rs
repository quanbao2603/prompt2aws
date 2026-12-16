//! Obstacle-aware candidate port side-pair generation and scoring across all 4 flow directions.

use std::collections::BTreeMap;

use p2a_schema::layout::PortSide;
use p2a_schema::{FlowDirection, ValidationIssue};

use crate::codes;
use crate::geometry::IntRect;
use crate::hierarchy::{EdgeHierarchyKind, Hierarchy};
use crate::result::{ContainerGeometry, NodeGeometry};
use crate::scene::{Scene, SceneEdge};

use super::corridor::{
    best_face_point_with_stub, evaluate_corridor, CorridorEvalQuery, CorridorObstacleIndex,
    FacePointQuery,
};

/// Resolves effective flow direction for `edge_id` using LCA container override if set,
/// otherwise falling back to page direction (D10).
pub(crate) fn effective_flow_direction(
    edge_id: &str,
    scene: &Scene,
    hierarchy: &Hierarchy,
) -> FlowDirection {
    hierarchy
        .edge_info
        .get(edge_id)
        .and_then(|info| info.lca_scope.as_ref())
        .and_then(|cid| scene.containers.get(cid))
        .and_then(|sc| sc.ov.direction)
        .unwrap_or(scene.direction)
}

/// Generates a bounded list (`<= 6`) of candidate `(source_side, target_side)` pairs
/// symmetrically across all 4 flow directions (`Lr`, `Rl`, `Tb`, `Bt`).
pub(crate) fn generate_candidate_side_pairs(
    src: IntRect,
    dst: IntRect,
    direction: FlowDirection,
    pinned_src: Option<PortSide>,
    pinned_dst: Option<PortSide>,
) -> Vec<(PortSide, PortSide)> {
    if let (Some(s), Some(d)) = (pinned_src, pinned_dst) {
        return vec![(s, d)];
    }

    let sc = src.center();
    let dc = dst.center();
    let (forward, backward, cross_neg, cross_pos, fwd_gap, bwd_gap, d_cross, cross_span) =
        match direction {
            FlowDirection::Lr => (
                PortSide::Right,
                PortSide::Left,
                PortSide::Top,
                PortSide::Bottom,
                dst.x - src.right(),
                src.x - dst.right(),
                dc.y - sc.y,
                src.h.max(dst.h),
            ),
            FlowDirection::Rl => (
                PortSide::Left,
                PortSide::Right,
                PortSide::Top,
                PortSide::Bottom,
                src.x - dst.right(),
                dst.x - src.right(),
                dc.y - sc.y,
                src.h.max(dst.h),
            ),
            FlowDirection::Tb => (
                PortSide::Bottom,
                PortSide::Top,
                PortSide::Left,
                PortSide::Right,
                dst.y - src.bottom(),
                src.y - dst.bottom(),
                dc.x - sc.x,
                src.w.max(dst.w),
            ),
            FlowDirection::Bt => (
                PortSide::Top,
                PortSide::Bottom,
                PortSide::Left,
                PortSide::Right,
                src.y - dst.bottom(),
                dst.y - src.bottom(),
                dc.x - sc.x,
                src.w.max(dst.w),
            ),
        };

    let cross_dir = if d_cross >= 0 { cross_pos } else { cross_neg };
    let opp_cross = opposite_side(cross_dir);
    let loop_side = if matches!(direction, FlowDirection::Lr | FlowDirection::Rl) {
        cross_neg
    } else {
        cross_pos
    };

    let mut raw = Vec::with_capacity(6);
    if fwd_gap >= 0 {
        raw.push((forward, backward));
        if d_cross != 0 {
            raw.push((forward, opp_cross));
            raw.push((cross_dir, backward));
            raw.push((cross_dir, opp_cross));
        } else {
            raw.push((cross_neg, cross_neg));
            raw.push((cross_pos, cross_pos));
        }
    } else if bwd_gap >= 0 {
        if d_cross.abs() <= cross_span {
            raw.push((loop_side, loop_side));
            raw.push((backward, forward));
            raw.push((opposite_side(loop_side), opposite_side(loop_side)));
            raw.push((cross_dir, opp_cross));
            raw.push((backward, opp_cross));
        } else {
            raw.push((cross_dir, opp_cross));
            raw.push((backward, forward));
            raw.push((cross_dir, forward));
            raw.push((backward, opp_cross));
            raw.push((loop_side, loop_side));
        }
    } else {
        raw.push((cross_dir, opp_cross));
        raw.push((forward, opp_cross));
        raw.push((cross_dir, backward));
        raw.push((forward, backward));
        raw.push((backward, forward));
    }

    let mut out = Vec::with_capacity(6);
    for (s, d) in raw {
        let pair = (pinned_src.unwrap_or(s), pinned_dst.unwrap_or(d));
        if !out.contains(&pair) {
            out.push(pair);
            if out.len() >= 6 {
                break;
            }
        }
    }
    if let Some(ps) = pinned_src {
        for cand_d in [backward, opp_cross, forward, cross_dir] {
            let pair = (ps, cand_d);
            if !out.contains(&pair) && out.len() < 6 {
                out.push(pair);
            }
        }
    }
    if let Some(pd) = pinned_dst {
        for cand_s in [forward, cross_dir, backward, opp_cross] {
            let pair = (cand_s, pd);
            if !out.contains(&pair) && out.len() < 6 {
                out.push(pair);
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CandidateScore {
    stub_failures: u32,
    u_turn_count: u32,
    priority_rank: u32,
    corridor_hard_hits: u32,
    corridor_header_hits: u32,
    min_bends: u32,
    approx_length: i64,
}

pub(crate) struct SidePairQuery<'a> {
    pub edge: &'a SceneEdge,
    pub src_rect: IntRect,
    pub dst_rect: IntRect,
    pub scene: &'a Scene,
    pub hierarchy: &'a Hierarchy,
    pub containers: &'a BTreeMap<String, ContainerGeometry>,
    pub nodes: &'a BTreeMap<String, NodeGeometry>,
    pub obstacle_index: &'a CorridorObstacleIndex,
}

pub(crate) fn select_best_side_pair(
    query: &SidePairQuery<'_>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> (PortSide, PortSide) {
    let SidePairQuery {
        edge,
        src_rect,
        dst_rect,
        scene,
        hierarchy,
        containers,
        nodes,
        obstacle_index,
    } = *query;
    let dir = effective_flow_direction(&edge.id, scene, hierarchy);
    let pinned_src = edge.ov.source_port.as_ref().map(|p| p.side);
    let pinned_dst = edge.ov.target_port.as_ref().map(|p| p.side);
    let candidates = generate_candidate_side_pairs(src_rect, dst_rect, dir, pinned_src, pinned_dst);

    let is_anc_desc = hierarchy
        .edge_info
        .get(&edge.id)
        .is_some_and(|i| i.kind == EdgeHierarchyKind::AncestorDescendant);
    let mut extra_hard = Vec::new();
    if !is_anc_desc {
        if let Some(c) = containers.get(&edge.effective_from) {
            extra_hard.push(c.outer_rect);
        }
        if edge.effective_to != edge.effective_from {
            if let Some(c) = containers.get(&edge.effective_to) {
                extra_hard.push(c.outer_rect);
            }
        }
    }
    let clearance = scene.metrics.clearance.max(scene.grid).max(8);

    let mut best_pair = candidates[0];
    let mut best_score: Option<CandidateScore> = None;

    for (rank, &(src_side, dst_side)) in candidates.iter().enumerate() {
        let (src_pt, src_ok) = best_face_point_with_stub(&FacePointQuery {
            entity_id: &edge.effective_from,
            side: src_side,
            pinned_permille: edge.ov.source_port.as_ref().map(|p| p.offset_permille),
            containers,
            nodes,
            index: obstacle_index,
            extra_hard: &extra_hard,
            clearance,
            grid: scene.grid,
        });
        let (dst_pt, dst_ok) = best_face_point_with_stub(&FacePointQuery {
            entity_id: &edge.effective_to,
            side: dst_side,
            pinned_permille: edge.ov.target_port.as_ref().map(|p| p.offset_permille),
            containers,
            nodes,
            index: obstacle_index,
            extra_hard: &extra_hard,
            clearance,
            grid: scene.grid,
        });
        let stub_failures = u32::from(!src_ok) + u32::from(!dst_ok);

        let (corridor_hard_hits, corridor_header_hits, u_turn_count, min_bends, approx_length) =
            evaluate_corridor(&CorridorEvalQuery {
                src_pt,
                src_side,
                dst_pt,
                dst_side,
                pad: clearance,
                index: obstacle_index,
                extra_hard: &extra_hard,
            });

        let score = CandidateScore {
            stub_failures,
            u_turn_count,
            priority_rank: rank as u32,
            corridor_hard_hits,
            corridor_header_hits,
            min_bends,
            approx_length,
        };
        if best_score.is_none_or(|b| score < b) {
            best_score = Some(score);
            best_pair = (src_side, dst_side);
        }
    }

    if let Some(score) = best_score {
        if score.stub_failures > 0 && (pinned_src.is_some() || pinned_dst.is_some()) {
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_INFEASIBLE_MANUAL_PIN,
                format!("layout_overrides.edges.{}", edge.id),
                format!(
                    "manual port pin on edge '{}' faces a hard obstacle; pin preserved",
                    edge.id
                ),
            ));
        }
    }

    best_pair
}

pub(crate) const fn side_delta(side: PortSide) -> (i32, i32) {
    match side {
        PortSide::Right => (1, 0),
        PortSide::Left => (-1, 0),
        PortSide::Bottom => (0, 1),
        PortSide::Top => (0, -1),
    }
}

pub(crate) const fn opposite_side(side: PortSide) -> PortSide {
    match side {
        PortSide::Top => PortSide::Bottom,
        PortSide::Bottom => PortSide::Top,
        PortSide::Left => PortSide::Right,
        PortSide::Right => PortSide::Left,
    }
}
