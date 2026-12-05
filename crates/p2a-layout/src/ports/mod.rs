//! P7: Port side selection, node body/label anchor rules (O5), container border
//! header-avoidance ports (O2), and deterministic port spreading `(i+1)/(k+1)`.

mod assign;

use std::collections::BTreeMap;

use p2a_schema::layout::{LabelPosition, PortSide};
use p2a_schema::FlowDirection;

use crate::geometry::{IntPoint, IntRect};
use crate::hierarchy::Hierarchy;
use crate::result::{AssignedPort, ContainerGeometry, NodeGeometry};

pub use self::assign::assign_and_spread_ports;

#[derive(Debug, Clone)]
pub struct ResolvedEdgePorts {
    pub source_side: PortSide,
    pub source_point: IntPoint,
    pub target_side: PortSide,
    pub target_point: IntPoint,
}

#[derive(Debug, Clone)]
pub(super) struct PortRequest {
    pub edge_id: String,
    pub is_source: bool,
    pub other_center: IntPoint,
    pub pinned_offset_permille: Option<u16>,
}

pub(super) fn push_entity_port(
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

pub(super) fn entity_anchor_box(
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
pub(super) fn side_usable_span(
    entity_id: &str,
    side: PortSide,
    containers: &BTreeMap<String, ContainerGeometry>,
    nodes: &BTreeMap<String, NodeGeometry>,
) -> (i32, i32, i32) {
    if let Some(n) = nodes.get(entity_id) {
        return node_side_usable_span(n, side);
    }
    if let Some(c) = containers.get(entity_id) {
        return container_side_usable_span(c, side);
    }
    (0, 0, 0)
}

fn node_side_usable_span(n: &NodeGeometry, side: PortSide) -> (i32, i32, i32) {
    let br = n.body_rect;
    let lr = n.label_rect;
    let has_label = !lr.is_empty();
    let inset = 4;
    match side {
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
    }
}

fn container_side_usable_span(c: &ContainerGeometry, side: PortSide) -> (i32, i32, i32) {
    let r = c.outer_rect;
    let inset = 12;
    match side {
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
    }
}

pub(super) fn choose_sides(
    src: IntRect,
    dst: IntRect,
    direction: FlowDirection,
) -> (PortSide, PortSide) {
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

pub(super) fn choose_ancestor_descendant_sides(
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

pub(super) const fn side_key(side: PortSide) -> u8 {
    match side {
        PortSide::Top => 0,
        PortSide::Right => 1,
        PortSide::Bottom => 2,
        PortSide::Left => 3,
    }
}

pub(super) const fn key_to_side(k: u8) -> PortSide {
    match k {
        0 => PortSide::Top,
        1 => PortSide::Right,
        2 => PortSide::Bottom,
        _ => PortSide::Left,
    }
}

pub(super) const fn side_name(side: PortSide) -> &'static str {
    match side {
        PortSide::Top => "top",
        PortSide::Right => "right",
        PortSide::Bottom => "bottom",
        PortSide::Left => "left",
    }
}
