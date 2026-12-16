//! Port assignment and deterministic face-spreading across nodes and container borders.

use std::collections::BTreeMap;

use p2a_schema::layout::PortSide;
use p2a_schema::ValidationIssue;

use crate::codes;
use crate::geometry::{snap_to_grid, IntPoint};
use crate::hierarchy::{EdgeHierarchyKind, Hierarchy};
use crate::result::{AnnotationGeometry, AssignedPort, ContainerGeometry, NodeGeometry};
use crate::scene::Scene;

use super::candidates::{select_best_side_pair, SidePairQuery};
use super::corridor::{has_clear_outward_stub, CorridorObstacleIndex};
use super::{
    choose_ancestor_descendant_sides, entity_anchor_box, key_to_side, push_entity_port, side_key,
    side_name, side_usable_span, PortRequest, ResolvedEdgePorts,
};

type ChosenSidesMap = BTreeMap<String, (PortSide, PortSide)>;
type FaceRequestsMap = BTreeMap<(String, u8), Vec<PortRequest>>;

/// Assigns source and target ports for all visible edges, spreads ports evenly on
/// each `(entity_id, side)`, and populates `ports` on `NodeGeometry` and `ContainerGeometry`.
pub fn assign_and_spread_ports(
    scene: &Scene,
    hierarchy: &Hierarchy,
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
    annotations: &BTreeMap<String, AnnotationGeometry>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> BTreeMap<String, ResolvedEdgePorts> {
    // Clear previous port assignments (supports two-pass re-assignment cleanly).
    for c in containers.values_mut() {
        c.ports.clear();
    }
    for n in nodes.values_mut() {
        n.ports.clear();
    }

    let obstacle_index = CorridorObstacleIndex::build(containers, nodes, annotations);
    let (chosen_sides, requests_by_face) = collect_port_requests(
        scene,
        hierarchy,
        containers,
        nodes,
        &obstacle_index,
        diagnostics,
    );

    let clearance = scene.metrics.clearance.max(scene.grid).max(8);

    let mut assigned_by_edge_end: BTreeMap<(String, bool), AssignedPort> = BTreeMap::new();
    for ((entity_id, sk), reqs) in requests_by_face {
        let side = key_to_side(sk);
        spread_face_ports(
            &entity_id,
            side,
            reqs,
            scene.grid,
            clearance,
            &obstacle_index,
            &mut FaceSpreadTarget {
                containers,
                nodes,
                assigned_by_edge_end: &mut assigned_by_edge_end,
                diagnostics,
            },
        );
    }

    sort_entity_ports(containers, nodes);
    resolve_edge_ports(
        scene,
        &chosen_sides,
        &assigned_by_edge_end,
        containers,
        nodes,
    )
}

fn collect_port_requests(
    scene: &Scene,
    hierarchy: &Hierarchy,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
    obstacle_index: &CorridorObstacleIndex,
    diagnostics: &mut Vec<ValidationIssue>,
) -> (ChosenSidesMap, FaceRequestsMap) {
    let mut chosen_sides: ChosenSidesMap = BTreeMap::new();
    let mut requests_by_face: FaceRequestsMap = BTreeMap::new();

    for edge in scene.edges.values() {
        let info = hierarchy.edge_info.get(&edge.id);
        let is_self_loop = info.is_some_and(|i| i.kind == EdgeHierarchyKind::SelfLoop);
        let is_anc_desc = info.is_some_and(|i| i.kind == EdgeHierarchyKind::AncestorDescendant);

        let src_rect = entity_anchor_box(&edge.effective_from, containers, nodes);
        let dst_rect = entity_anchor_box(&edge.effective_to, containers, nodes);

        let (auto_src_side, auto_dst_side) = if is_self_loop {
            (PortSide::Top, PortSide::Right)
        } else if is_anc_desc {
            choose_ancestor_descendant_sides(
                &edge.effective_from,
                &edge.effective_to,
                src_rect,
                dst_rect,
                hierarchy,
            )
        } else {
            select_best_side_pair(
                &SidePairQuery {
                    edge,
                    src_rect,
                    dst_rect,
                    scene,
                    hierarchy,
                    containers,
                    nodes,
                    obstacle_index,
                },
                diagnostics,
            )
        };

        let src_side = edge
            .ov
            .source_port
            .as_ref()
            .map(|p| p.side)
            .unwrap_or(auto_src_side);
        let dst_side = edge
            .ov
            .target_port
            .as_ref()
            .map(|p| p.side)
            .unwrap_or(auto_dst_side);

        chosen_sides.insert(edge.id.clone(), (src_side, dst_side));

        requests_by_face
            .entry((edge.effective_from.clone(), side_key(src_side)))
            .or_default()
            .push(PortRequest {
                edge_id: edge.id.clone(),
                is_source: true,
                other_center: dst_rect.center(),
                pinned_offset_permille: edge.ov.source_port.as_ref().map(|p| p.offset_permille),
            });

        requests_by_face
            .entry((edge.effective_to.clone(), side_key(dst_side)))
            .or_default()
            .push(PortRequest {
                edge_id: edge.id.clone(),
                is_source: false,
                other_center: src_rect.center(),
                pinned_offset_permille: edge.ov.target_port.as_ref().map(|p| p.offset_permille),
            });
    }

    (chosen_sides, requests_by_face)
}

struct FaceSpreadTarget<'a> {
    containers: &'a mut BTreeMap<String, ContainerGeometry>,
    nodes: &'a mut BTreeMap<String, NodeGeometry>,
    assigned_by_edge_end: &'a mut BTreeMap<(String, bool), AssignedPort>,
    diagnostics: &'a mut Vec<ValidationIssue>,
}

struct FaceSpan {
    side: PortSide,
    is_horizontal: bool,
    fixed_coord: i32,
    start: i32,
    end: i32,
    usable_len: i32,
}

fn spread_face_ports(
    entity_id: &str,
    side: PortSide,
    mut reqs: Vec<PortRequest>,
    grid: i32,
    clearance: i32,
    obstacle_index: &CorridorObstacleIndex,
    target: &mut FaceSpreadTarget<'_>,
) {
    let is_horizontal = matches!(side, PortSide::Top | PortSide::Bottom);

    let mut auto_reqs: Vec<PortRequest> = Vec::new();
    let mut pinned_reqs: Vec<PortRequest> = Vec::new();
    for req in reqs.drain(..) {
        if req.pinned_offset_permille.is_some() {
            pinned_reqs.push(req);
        } else {
            auto_reqs.push(req);
        }
    }

    // Sort auto ports by opposite endpoint's cross-axis coordinate, tie-break by edge_id.
    auto_reqs.sort_by(|a, b| {
        let ca = if is_horizontal {
            a.other_center.x
        } else {
            a.other_center.y
        };
        let cb = if is_horizontal {
            b.other_center.x
        } else {
            b.other_center.y
        };
        ca.cmp(&cb)
            .then_with(|| a.edge_id.cmp(&b.edge_id))
            .then_with(|| a.is_source.cmp(&b.is_source))
    });

    let (fixed_coord, start, end) =
        side_usable_span(entity_id, side, target.containers, target.nodes);
    let span = FaceSpan {
        side,
        is_horizontal,
        fixed_coord,
        start,
        end,
        usable_len: end.saturating_sub(start).max(0),
    };

    assign_auto_face_ports(
        AutoFacePortInput {
            entity_id,
            span: &span,
            auto_reqs,
            pinned_reqs: &pinned_reqs,
            grid,
            clearance,
            obstacle_index,
        },
        target,
    );
    assign_pinned_face_ports(entity_id, &span, pinned_reqs, target);
}

struct AutoFacePortInput<'a> {
    entity_id: &'a str,
    span: &'a FaceSpan,
    auto_reqs: Vec<PortRequest>,
    pinned_reqs: &'a [PortRequest],
    grid: i32,
    clearance: i32,
    obstacle_index: &'a CorridorObstacleIndex,
}

fn assign_auto_face_ports(input: AutoFacePortInput<'_>, target: &mut FaceSpreadTarget<'_>) {
    let AutoFacePortInput {
        entity_id,
        span,
        auto_reqs,
        pinned_reqs,
        grid,
        clearance,
        obstacle_index,
    } = input;
    let k = auto_reqs.len();
    if k > 1
        && span.usable_len
            < i32::try_from(k - 1)
                .unwrap_or(i32::MAX)
                .saturating_mul(grid)
    {
        target.diagnostics.push(ValidationIssue::warning(
            codes::LAYOUT_PORT_OVERFLOW,
            format!("topology.entities.{entity_id}"),
            format!(
                "entity '{entity_id}' has {k} edges on side '{}' exceeding grid slot capacity; ports shared",
                side_name(span.side)
            ),
        ));
    }

    let pinned_alongs: Vec<i32> = pinned_reqs
        .iter()
        .map(|req| {
            let permille = req.pinned_offset_permille.unwrap_or(500);
            span.start.saturating_add(
                i32::try_from((i64::from(span.usable_len) * i64::from(permille)) / 1000)
                    .unwrap_or(0),
            )
        })
        .collect();

    let mut used_auto_alongs: Vec<i32> = Vec::with_capacity(k);

    for (i, req) in auto_reqs.into_iter().enumerate() {
        let permille_u64 = ((i as u64 + 1) * 1000) / (k as u64 + 1);
        let permille = u16::try_from(permille_u64.min(1000)).unwrap_or(500);
        let raw_along = span.start.saturating_add(
            i32::try_from((i64::from(span.usable_len) * i64::from(permille)) / 1000).unwrap_or(0),
        );
        let mut along = if span.usable_len >= grid * 2 {
            snap_to_grid(raw_along, grid).clamp(span.start, span.end)
        } else {
            raw_along.clamp(span.start, span.end)
        };
        // Avoid colliding with a manually pinned port, previously placed auto port, or blocked outward stub.
        let make_pt = |pos: i32| {
            if span.is_horizontal {
                IntPoint::new(pos, span.fixed_coord)
            } else {
                IntPoint::new(span.fixed_coord, pos)
            }
        };
        let slot_gap = grid.min(6);
        let is_slot_bad = |pos: i32| {
            let collides_pin = pinned_alongs.iter().any(|&p| (p - pos).abs() < slot_gap);
            let collides_auto = used_auto_alongs.iter().any(|&u| (u - pos).abs() < slot_gap);
            let stub_blocked =
                !has_clear_outward_stub(make_pt(pos), span.side, obstacle_index, &[], clearance);
            collides_pin || collides_auto || stub_blocked
        };
        if span.usable_len >= grid && is_slot_bad(along) {
            let step = grid.max(4);
            let max_steps = (span.usable_len / step).clamp(1, 16);
            for d in 1..=max_steps {
                let cand_plus = along.saturating_add(step * d);
                if cand_plus <= span.end && !is_slot_bad(cand_plus) {
                    along = cand_plus;
                    break;
                }
                let cand_minus = along.saturating_sub(step * d);
                if cand_minus >= span.start && !is_slot_bad(cand_minus) {
                    along = cand_minus;
                    break;
                }
            }
        }
        used_auto_alongs.push(along);
        let point = make_pt(along);
        let ap = AssignedPort {
            edge_id: req.edge_id.clone(),
            is_source: req.is_source,
            side: span.side,
            offset_permille: permille,
            point,
        };
        push_entity_port(entity_id, ap.clone(), target.containers, target.nodes);
        target
            .assigned_by_edge_end
            .insert((req.edge_id, req.is_source), ap);
    }
}

fn assign_pinned_face_ports(
    entity_id: &str,
    span: &FaceSpan,
    pinned_reqs: Vec<PortRequest>,
    target: &mut FaceSpreadTarget<'_>,
) {
    let mut seen_points: Vec<IntPoint> = Vec::new();
    for req in pinned_reqs {
        let permille = req.pinned_offset_permille.unwrap_or(500);
        let along = span.start.saturating_add(
            i32::try_from((i64::from(span.usable_len) * i64::from(permille)) / 1000).unwrap_or(0),
        );
        let point = if span.is_horizontal {
            IntPoint::new(along, span.fixed_coord)
        } else {
            IntPoint::new(span.fixed_coord, along)
        };
        if seen_points.contains(&point) {
            target.diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_INFEASIBLE_MANUAL_PIN,
                format!("layout_overrides.edges.{}", req.edge_id),
                format!(
                    "manual port pin on edge '{}' collides with another pinned port on '{entity_id}'; pin preserved",
                    req.edge_id
                ),
            ));
        }
        seen_points.push(point);
        let ap = AssignedPort {
            edge_id: req.edge_id.clone(),
            is_source: req.is_source,
            side: span.side,
            offset_permille: permille,
            point,
        };
        push_entity_port(entity_id, ap.clone(), target.containers, target.nodes);
        target
            .assigned_by_edge_end
            .insert((req.edge_id, req.is_source), ap);
    }
}

fn sort_entity_ports(
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
) {
    let cmp_ports = |a: &AssignedPort, b: &AssignedPort| {
        side_key(a.side)
            .cmp(&side_key(b.side))
            .then_with(|| a.offset_permille.cmp(&b.offset_permille))
            .then_with(|| a.edge_id.cmp(&b.edge_id))
    };
    for c in containers.values_mut() {
        c.ports.sort_by(cmp_ports);
    }
    for n in nodes.values_mut() {
        n.ports.sort_by(cmp_ports);
    }
}

fn resolve_edge_ports(
    scene: &Scene,
    chosen_sides: &ChosenSidesMap,
    assigned_by_edge_end: &BTreeMap<(String, bool), AssignedPort>,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> BTreeMap<String, ResolvedEdgePorts> {
    let mut out = BTreeMap::new();
    for edge in scene.edges.values() {
        let (src_side, dst_side) = chosen_sides
            .get(&edge.id)
            .copied()
            .unwrap_or((PortSide::Right, PortSide::Left));
        let src_ap = assigned_by_edge_end.get(&(edge.id.clone(), true));
        let dst_ap = assigned_by_edge_end.get(&(edge.id.clone(), false));
        let src_pt = src_ap
            .map(|a| a.point)
            .unwrap_or_else(|| entity_anchor_box(&edge.effective_from, containers, nodes).center());
        let dst_pt = dst_ap
            .map(|a| a.point)
            .unwrap_or_else(|| entity_anchor_box(&edge.effective_to, containers, nodes).center());
        out.insert(
            edge.id.clone(),
            ResolvedEdgePorts {
                source_side: src_side,
                source_point: src_pt,
                target_side: dst_side,
                target_point: dst_pt,
            },
        );
    }
    out
}
