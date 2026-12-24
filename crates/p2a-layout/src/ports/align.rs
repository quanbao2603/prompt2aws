//! Post-spread opposite-face port alignment pass to eliminate unnecessary micro-jogs.
//!
//! When an auto-spread port on a forward opposite pair (`Right <-> Left` or `Bottom <-> Top`)
//! differs from its partner (e.g. due to multi-port face spreading or 1-line vs 2-line label
//! height differences), this pass snaps both auto endpoints onto a shared grid coordinate within
//! their comfortable middle face zones if the straight corridor is completely obstacle-free.

use std::collections::BTreeMap;

use p2a_schema::layout::PortSide;

use crate::geometry::{IntPoint, Segment};
use crate::hierarchy::{EdgeHierarchyKind, Hierarchy};
use crate::result::{AssignedPort, ContainerGeometry, NodeGeometry};
use crate::scene::Scene;

use super::align_check::{
    along_of, build_endpoint_plan, build_ranked_candidates, collect_endpoint_container_hard,
    collect_related_ids, detect_reverse_flow, is_clean_straight_candidate, CandidateCheck,
    EndpointQuery, FacePortsMap,
};
use super::candidates::effective_flow_direction;
use super::corridor::CorridorObstacleIndex;
use super::side_key;

struct PortCommit<'a> {
    entity_id: &'a str,
    edge_id: &'a str,
    is_source: bool,
    new_point: IntPoint,
    new_permille: Option<u16>,
    new_along: i32,
}

/// Aligns pairs of auto-assigned ports on opposite faces onto a shared straight track
/// whenever a clear, obstacle-free straight segment exists within both middle face zones.
pub(super) fn align_opposite_face_ports(
    scene: &Scene,
    hierarchy: &Hierarchy,
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
    obstacle_index: &CorridorObstacleIndex,
    clearance: i32,
    assigned_by_edge_end: &mut BTreeMap<(String, bool), AssignedPort>,
) {
    let mut face_ports = build_face_ports_map(scene, assigned_by_edge_end);
    let mut claimed_segments: Vec<Segment> = Vec::new();
    let grid = scene.grid.max(4);

    for edge in scene.edges.values() {
        let Some(info) = hierarchy.edge_info.get(&edge.id) else {
            continue;
        };
        if matches!(
            info.kind,
            EdgeHierarchyKind::SelfLoop | EdgeHierarchyKind::AncestorDescendant
        ) || !edge.ov.waypoints.is_empty()
        {
            continue;
        }
        let (src_is_pinned, dst_is_pinned) =
            (edge.ov.source_port.is_some(), edge.ov.target_port.is_some());
        if src_is_pinned && dst_is_pinned {
            continue;
        }
        let (Some(src_ap), Some(dst_ap)) = (
            assigned_by_edge_end.get(&(edge.id.clone(), true)).cloned(),
            assigned_by_edge_end.get(&(edge.id.clone(), false)).cloned(),
        ) else {
            continue;
        };
        if !is_forward_opposite_faces(src_ap.side, dst_ap.side, src_ap.point, dst_ap.point) {
            continue;
        }
        let is_horiz = matches!(src_ap.side, PortSide::Top | PortSide::Bottom);
        if along_of(src_ap.point, is_horiz) == along_of(dst_ap.point, is_horiz) {
            continue;
        }
        let Some(src_plan) = build_endpoint_plan(
            EndpointQuery {
                entity_id: &edge.effective_from,
                edge_id: &edge.id,
                is_source: true,
                side: src_ap.side,
                cur_point: src_ap.point,
                is_pinned: src_is_pinned,
                grid,
            },
            containers,
            nodes,
            &face_ports,
        ) else {
            continue;
        };
        let Some(dst_plan) = build_endpoint_plan(
            EndpointQuery {
                entity_id: &edge.effective_to,
                edge_id: &edge.id,
                is_source: false,
                side: dst_ap.side,
                cur_point: dst_ap.point,
                is_pinned: dst_is_pinned,
                grid,
            },
            containers,
            nodes,
            &face_ports,
        ) else {
            continue;
        };
        let (cand_lo, cand_hi) = (src_plan.lo.max(dst_plan.lo), src_plan.hi.min(dst_plan.hi));
        if cand_lo > cand_hi {
            continue;
        }
        let candidates = build_ranked_candidates(
            cand_lo,
            cand_hi,
            grid,
            &[src_plan.cur_along, dst_plan.cur_along],
            src_is_pinned || dst_is_pinned,
            src_plan.center,
            dst_plan.center,
        );
        if candidates.is_empty() {
            continue;
        }

        let extra_hard = collect_endpoint_container_hard(edge, containers);
        let dir = effective_flow_direction(&edge.id, scene, hierarchy);
        let is_reverse = detect_reverse_flow(edge, dir, containers, nodes);
        let related_ids = collect_related_ids(edge, hierarchy);

        for cand_along in candidates {
            let new_src_pt = src_plan.point_at(cand_along);
            let new_dst_pt = dst_plan.point_at(cand_along);
            if new_src_pt == src_ap.point && new_dst_pt == dst_ap.point {
                break;
            }
            let straight_seg = Segment::new(new_src_pt, new_dst_pt);
            let check = CandidateCheck {
                straight_seg,
                src_pt: new_src_pt,
                src_side: src_ap.side,
                dst_pt: new_dst_pt,
                dst_side: dst_ap.side,
                extra_hard: &extra_hard,
                is_reverse,
                related_ids: &related_ids,
                obstacle_index,
                clearance,
                containers,
                claimed_segments: &claimed_segments,
            };
            if !is_clean_straight_candidate(&check) {
                continue;
            }
            claimed_segments.push(straight_seg);
            commit_endpoint_update(
                &PortCommit {
                    entity_id: &edge.effective_from,
                    edge_id: &edge.id,
                    is_source: true,
                    new_point: new_src_pt,
                    new_permille: (!src_is_pinned).then(|| src_plan.permille_at(cand_along)),
                    new_along: cand_along,
                },
                containers,
                nodes,
                assigned_by_edge_end,
                &mut face_ports,
            );
            commit_endpoint_update(
                &PortCommit {
                    entity_id: &edge.effective_to,
                    edge_id: &edge.id,
                    is_source: false,
                    new_point: new_dst_pt,
                    new_permille: (!dst_is_pinned).then(|| dst_plan.permille_at(cand_along)),
                    new_along: cand_along,
                },
                containers,
                nodes,
                assigned_by_edge_end,
                &mut face_ports,
            );
            break;
        }
    }
}

fn is_forward_opposite_faces(
    src_side: PortSide,
    dst_side: PortSide,
    src_pt: IntPoint,
    dst_pt: IntPoint,
) -> bool {
    match (src_side, dst_side) {
        (PortSide::Right, PortSide::Left) => src_pt.x < dst_pt.x,
        (PortSide::Left, PortSide::Right) => src_pt.x > dst_pt.x,
        (PortSide::Bottom, PortSide::Top) => src_pt.y < dst_pt.y,
        (PortSide::Top, PortSide::Bottom) => src_pt.y > dst_pt.y,
        _ => false,
    }
}

fn build_face_ports_map(
    scene: &Scene,
    assigned_by_edge_end: &BTreeMap<(String, bool), AssignedPort>,
) -> FacePortsMap {
    let mut map: FacePortsMap = BTreeMap::new();
    for ((edge_id, is_source), ap) in assigned_by_edge_end {
        let Some(edge) = scene.edges.get(edge_id) else {
            continue;
        };
        let entity_id = if *is_source {
            &edge.effective_from
        } else {
            &edge.effective_to
        };
        let is_horiz = matches!(ap.side, PortSide::Top | PortSide::Bottom);
        let along = along_of(ap.point, is_horiz);
        map.entry((entity_id.clone(), side_key(ap.side)))
            .or_default()
            .push((edge_id.clone(), *is_source, along));
    }
    map
}

fn commit_endpoint_update(
    commit: &PortCommit<'_>,
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
    assigned_by_edge_end: &mut BTreeMap<(String, bool), AssignedPort>,
    face_ports: &mut FacePortsMap,
) {
    let mut side = PortSide::Left;
    if let Some(ap) = assigned_by_edge_end.get_mut(&(commit.edge_id.to_string(), commit.is_source))
    {
        ap.point = commit.new_point;
        if let Some(p) = commit.new_permille {
            ap.offset_permille = p;
        }
        side = ap.side;
    }
    let apply = |port: &mut AssignedPort| {
        if port.edge_id == commit.edge_id && port.is_source == commit.is_source {
            port.point = commit.new_point;
            if let Some(p) = commit.new_permille {
                port.offset_permille = p;
            }
        }
    };
    if let Some(c) = containers.get_mut(commit.entity_id) {
        for p in &mut c.ports {
            apply(p);
        }
    } else if let Some(n) = nodes.get_mut(commit.entity_id) {
        for p in &mut n.ports {
            apply(p);
        }
    }
    if let Some(list) = face_ports.get_mut(&(commit.entity_id.to_string(), side_key(side))) {
        for entry in list.iter_mut() {
            if entry.0 == commit.edge_id && entry.1 == commit.is_source {
                entry.2 = commit.new_along;
            }
        }
    }
}
