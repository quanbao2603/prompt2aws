//! P7: Port side selection, node body/label anchor rules (O5), container border
//! header-avoidance ports (O2), and deterministic port spreading `(i+1)/(k+1)`.

use std::collections::BTreeMap;

use p2a_schema::layout::{LabelPosition, PortSide};
use p2a_schema::{FlowDirection, ValidationIssue};

use crate::codes;
use crate::geometry::{snap_to_grid, IntPoint, IntRect};
use crate::hierarchy::{EdgeHierarchyKind, Hierarchy};
use crate::result::{AssignedPort, ContainerGeometry, NodeGeometry};
use crate::scene::Scene;

#[derive(Debug, Clone)]
pub struct ResolvedEdgePorts {
    pub source_side: PortSide,
    pub source_point: IntPoint,
    pub target_side: PortSide,
    pub target_point: IntPoint,
}

#[derive(Debug, Clone)]
struct PortRequest {
    edge_id: String,
    is_source: bool,
    other_center: IntPoint,
    pinned_offset_permille: Option<u16>,
}

/// Assigns source and target ports for all visible edges, spreads ports evenly on
/// each `(entity_id, side)`, and populates `ports` on `NodeGeometry` and `ContainerGeometry`.
pub fn assign_and_spread_ports(
    scene: &Scene,
    hierarchy: &Hierarchy,
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
    diagnostics: &mut Vec<ValidationIssue>,
) -> BTreeMap<String, ResolvedEdgePorts> {
    // Clear previous port assignments (supports two-pass re-assignment cleanly).
    for c in containers.values_mut() {
        c.ports.clear();
    }
    for n in nodes.values_mut() {
        n.ports.clear();
    }

    let mut chosen_sides: BTreeMap<String, (PortSide, PortSide)> = BTreeMap::new();
    let mut requests_by_face: BTreeMap<(String, u8), Vec<PortRequest>> = BTreeMap::new();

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
            choose_sides(src_rect, dst_rect, scene.direction)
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

    // Spread ports along each `(entity_id, side)`.
    let mut assigned_by_edge_end: BTreeMap<(String, bool), AssignedPort> = BTreeMap::new();

    for ((entity_id, sk), mut reqs) in requests_by_face {
        let side = key_to_side(sk);
        let is_horizontal_side = matches!(side, PortSide::Top | PortSide::Bottom);

        // Separate pinned-offset ports from auto-spread ports.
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
            let ca = if is_horizontal_side {
                a.other_center.x
            } else {
                a.other_center.y
            };
            let cb = if is_horizontal_side {
                b.other_center.x
            } else {
                b.other_center.y
            };
            ca.cmp(&cb)
                .then_with(|| a.edge_id.cmp(&b.edge_id))
                .then_with(|| a.is_source.cmp(&b.is_source))
        });

        let (fixed_coord, span_start, span_end) =
            side_usable_span(&entity_id, side, containers, nodes);
        let usable_len = span_end.saturating_sub(span_start).max(0);
        let k = auto_reqs.len();

        if k > 1
            && usable_len
                < i32::try_from(k - 1)
                    .unwrap_or(i32::MAX)
                    .saturating_mul(scene.grid)
        {
            diagnostics.push(ValidationIssue::warning(
                codes::LAYOUT_PORT_OVERFLOW,
                format!("topology.entities.{entity_id}"),
                format!(
                    "entity '{entity_id}' has {k} edges on side '{}' exceeding grid slot capacity; ports shared",
                    side_name(side)
                ),
            ));
        }

        for (i, req) in auto_reqs.into_iter().enumerate() {
            let permille_u64 = ((i as u64 + 1) * 1000) / (k as u64 + 1);
            let permille = u16::try_from(permille_u64.min(1000)).unwrap_or(500);
            let raw_along = span_start.saturating_add(
                i32::try_from((i64::from(usable_len) * i64::from(permille)) / 1000).unwrap_or(0),
            );
            let along = if usable_len >= scene.grid * 2 {
                snap_to_grid(raw_along, scene.grid).clamp(span_start, span_end)
            } else {
                raw_along.clamp(span_start, span_end)
            };
            let point = if is_horizontal_side {
                IntPoint::new(along, fixed_coord)
            } else {
                IntPoint::new(fixed_coord, along)
            };
            let ap = AssignedPort {
                edge_id: req.edge_id.clone(),
                is_source: req.is_source,
                side,
                offset_permille: permille,
                point,
            };
            push_entity_port(&entity_id, ap.clone(), containers, nodes);
            assigned_by_edge_end.insert((req.edge_id, req.is_source), ap);
        }

        for req in pinned_reqs {
            let permille = req.pinned_offset_permille.unwrap_or(500);
            let along = span_start.saturating_add(
                i32::try_from((i64::from(usable_len) * i64::from(permille)) / 1000).unwrap_or(0),
            );
            let point = if is_horizontal_side {
                IntPoint::new(along, fixed_coord)
            } else {
                IntPoint::new(fixed_coord, along)
            };
            let ap = AssignedPort {
                edge_id: req.edge_id.clone(),
                is_source: req.is_source,
                side,
                offset_permille: permille,
                point,
            };
            push_entity_port(&entity_id, ap.clone(), containers, nodes);
            assigned_by_edge_end.insert((req.edge_id, req.is_source), ap);
        }
    }

    // Sort entity port lists deterministically.
    for c in containers.values_mut() {
        c.ports.sort_by(|a, b| {
            side_key(a.side)
                .cmp(&side_key(b.side))
                .then_with(|| a.offset_permille.cmp(&b.offset_permille))
                .then_with(|| a.edge_id.cmp(&b.edge_id))
        });
    }
    for n in nodes.values_mut() {
        n.ports.sort_by(|a, b| {
            side_key(a.side)
                .cmp(&side_key(b.side))
                .then_with(|| a.offset_permille.cmp(&b.offset_permille))
                .then_with(|| a.edge_id.cmp(&b.edge_id))
        });
    }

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

fn push_entity_port(
    entity_id: &str,
    port: AssignedPort,
    containers: &mut BTreeMap<String, ContainerGeometry>,
    nodes: &mut BTreeMap<String, NodeGeometry>,
) {
    if let Some(c) = containers.get_mut(entity_id) {
        c.ports.push(port);
    } else if let Some(n) = nodes.get_mut(entity_id) {
        n.ports.push(port);
    }
}

fn entity_anchor_box(
    entity_id: &str,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> IntRect {
    if let Some(c) = containers.get(entity_id) {
        return c.outer_rect;
    }
    if let Some(n) = nodes.get(entity_id) {
        return n.body_rect;
    }
    IntRect::ZERO
}

/// Computes `(fixed_axis_coord, usable_start, usable_end)` for attaching ports to a face.
///
/// Enforces O5 (bottom port of an icon node with bottom label attaches to `label_rect.bottom()`)
/// and O2 (top port of a container avoids its header title rect).
fn side_usable_span(
    entity_id: &str,
    side: PortSide,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> (i32, i32, i32) {
    if let Some(n) = nodes.get(entity_id) {
        let br = n.body_rect;
        let lr = n.label_rect;
        let has_label = !lr.is_empty();
        let inset = 4;
        return match side {
            PortSide::Top => {
                if has_label && n.label_position == LabelPosition::Top {
                    (lr.y, lr.x + inset, (lr.right() - inset).max(lr.x + inset))
                } else {
                    (br.y, br.x + inset, (br.right() - inset).max(br.x + inset))
                }
            }
            PortSide::Bottom => {
                if has_label && n.label_position == LabelPosition::Bottom {
                    let s = lr.x.max(br.x).min(lr.right());
                    let e = lr.right().min(br.right()).max(s);
                    let (start, end) = if e - s >= 16 {
                        (s + inset, e - inset)
                    } else {
                        (lr.x + inset, (lr.right() - inset).max(lr.x + inset))
                    };
                    (lr.bottom(), start, end.max(start))
                } else {
                    (
                        br.bottom(),
                        br.x + inset,
                        (br.right() - inset).max(br.x + inset),
                    )
                }
            }
            PortSide::Left => {
                if has_label && n.label_position == LabelPosition::Left {
                    (lr.x, lr.y + inset, (lr.bottom() - inset).max(lr.y + inset))
                } else {
                    (br.x, br.y + inset, (br.bottom() - inset).max(br.y + inset))
                }
            }
            PortSide::Right => {
                if has_label && n.label_position == LabelPosition::Right {
                    (
                        lr.right(),
                        lr.y + inset,
                        (lr.bottom() - inset).max(lr.y + inset),
                    )
                } else {
                    (
                        br.right(),
                        br.y + inset,
                        (br.bottom() - inset).max(br.y + inset),
                    )
                }
            }
        };
    }

    if let Some(c) = containers.get(entity_id) {
        let r = c.outer_rect;
        let inset = 12;
        return match side {
            PortSide::Top => {
                // Avoid container header title region if space remains to its right.
                let after_title = c.title_rect.right().saturating_add(12);
                let right_end = r.right().saturating_sub(inset);
                if right_end > after_title + 16 {
                    (r.y, after_title, right_end)
                } else {
                    (r.y, r.x + inset, right_end.max(r.x + inset))
                }
            }
            PortSide::Bottom => (
                r.bottom(),
                r.x + inset,
                (r.right() - inset).max(r.x + inset),
            ),
            PortSide::Left => {
                let start = c.header_rect.bottom().saturating_add(8).min(r.bottom());
                let end = r.bottom().saturating_sub(inset).max(start);
                (r.x, start, end)
            }
            PortSide::Right => {
                let start = c.header_rect.bottom().saturating_add(8).min(r.bottom());
                let end = r.bottom().saturating_sub(inset).max(start);
                (r.right(), start, end)
            }
        };
    }

    (0, 0, 0)
}

fn choose_sides(src: IntRect, dst: IntRect, direction: FlowDirection) -> (PortSide, PortSide) {
    let sc = src.center();
    let dc = dst.center();
    let dx = dc.x - sc.x;
    let dy = dc.y - sc.y;

    match direction {
        FlowDirection::Lr => {
            if dst.x >= src.right() {
                (PortSide::Right, PortSide::Left)
            } else if src.x >= dst.right() {
                // Back-edge in LR: prefer vertical corridor exit/entry when offset vertically,
                // or top-to-top loop when roughly aligned horizontally.
                if dy.abs() <= src.h.max(dst.h) {
                    (PortSide::Top, PortSide::Top)
                } else if dy > 0 {
                    (PortSide::Bottom, PortSide::Top)
                } else {
                    (PortSide::Top, PortSide::Bottom)
                }
            } else if dy >= 0 {
                (PortSide::Bottom, PortSide::Top)
            } else {
                (PortSide::Top, PortSide::Bottom)
            }
        }
        FlowDirection::Rl => {
            if src.x >= dst.right() {
                (PortSide::Left, PortSide::Right)
            } else if dst.x >= src.right() {
                if dy.abs() <= src.h.max(dst.h) {
                    (PortSide::Top, PortSide::Top)
                } else if dy > 0 {
                    (PortSide::Bottom, PortSide::Top)
                } else {
                    (PortSide::Top, PortSide::Bottom)
                }
            } else if dy >= 0 {
                (PortSide::Bottom, PortSide::Top)
            } else {
                (PortSide::Top, PortSide::Bottom)
            }
        }
        FlowDirection::Tb => {
            if dst.y >= src.bottom() {
                (PortSide::Bottom, PortSide::Top)
            } else if src.y >= dst.bottom() {
                if dx.abs() <= src.w.max(dst.w) {
                    (PortSide::Right, PortSide::Right)
                } else if dx > 0 {
                    (PortSide::Right, PortSide::Left)
                } else {
                    (PortSide::Left, PortSide::Right)
                }
            } else if dx >= 0 {
                (PortSide::Right, PortSide::Left)
            } else {
                (PortSide::Left, PortSide::Right)
            }
        }
        FlowDirection::Bt => {
            if src.y >= dst.bottom() {
                (PortSide::Top, PortSide::Bottom)
            } else if dst.y >= src.bottom() {
                if dx.abs() <= src.w.max(dst.w) {
                    (PortSide::Right, PortSide::Right)
                } else if dx > 0 {
                    (PortSide::Right, PortSide::Left)
                } else {
                    (PortSide::Left, PortSide::Right)
                }
            } else if dx >= 0 {
                (PortSide::Right, PortSide::Left)
            } else {
                (PortSide::Left, PortSide::Right)
            }
        }
    }
}

fn choose_ancestor_descendant_sides(
    from_id: &str,
    to_id: &str,
    src_rect: IntRect,
    dst_rect: IntRect,
    hierarchy: &Hierarchy,
) -> (PortSide, PortSide) {
    let from_is_anc = hierarchy.is_strict_ancestor(from_id, to_id);
    let (anc_r, desc_r) = if from_is_anc {
        (src_rect, dst_rect)
    } else {
        (dst_rect, src_rect)
    };
    let dc = desc_r.center();
    let d_left = (dc.x - anc_r.x).abs();
    let d_right = (anc_r.right() - dc.x).abs();
    let d_top = (dc.y - anc_r.y).abs();
    let d_bottom = (anc_r.bottom() - dc.y).abs();
    let min_d = d_left.min(d_right).min(d_top).min(d_bottom);
    let side = if min_d == d_left {
        PortSide::Left
    } else if min_d == d_right {
        PortSide::Right
    } else if min_d == d_bottom {
        PortSide::Bottom
    } else {
        PortSide::Top
    };
    (side, side)
}

const fn side_key(side: PortSide) -> u8 {
    match side {
        PortSide::Top => 0,
        PortSide::Right => 1,
        PortSide::Bottom => 2,
        PortSide::Left => 3,
    }
}

const fn key_to_side(k: u8) -> PortSide {
    match k {
        0 => PortSide::Top,
        1 => PortSide::Right,
        2 => PortSide::Bottom,
        _ => PortSide::Left,
    }
}

const fn side_name(side: PortSide) -> &'static str {
    match side {
        PortSide::Top => "top",
        PortSide::Right => "right",
        PortSide::Bottom => "bottom",
        PortSide::Left => "left",
    }
}
