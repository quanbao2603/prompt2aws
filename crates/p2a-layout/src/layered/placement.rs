//! P4.6–P4.8: Layer-axis & balanced cross-axis coordinate assignment and flow-direction mapping.

use std::collections::BTreeMap;

use p2a_schema::FlowDirection;

use crate::geometry::{snap_to_grid, snap_up_to_grid, IntPoint, IntSize};
use crate::hierarchy::LiftedEdge;
use crate::metrics::LayoutMetrics;
use crate::place::{assign_balanced_cross_coords, CrossCoordRequest};
use crate::scene::SceneEdge;

use super::ComponentPlacement;

pub(super) struct LayeredPlacementInput<'a> {
    pub nodes: &'a [String],
    pub child_sizes: &'a BTreeMap<String, IntSize>,
    pub lifted_edges: &'a [&'a LiftedEdge],
    pub scene_edges: &'a BTreeMap<String, SceneEdge>,
    pub layer: &'a [usize],
    pub real_layers: &'a [Vec<usize>],
    pub gap_edge_counts: &'a [usize],
    pub adj: &'a [Vec<(usize, usize)>],
    pub rev_adj: &'a [Vec<(usize, usize)>],
    pub direction: FlowDirection,
    pub metrics: &'a LayoutMetrics,
    pub grid: i32,
}

pub(super) fn place_layered_component(input: &LayeredPlacementInput<'_>) -> ComponentPlacement {
    let n = input.nodes.len();
    let is_vertical_flow = matches!(input.direction, FlowDirection::Tb | FlowDirection::Bt);
    let layer_extent = |u: usize| -> i32 {
        let sz = input
            .child_sizes
            .get(&input.nodes[u])
            .copied()
            .unwrap_or(IntSize::ZERO);
        if is_vertical_flow {
            sz.h
        } else {
            sz.w
        }
    };
    let cross_extent = |u: usize| -> i32 {
        let sz = input
            .child_sizes
            .get(&input.nodes[u])
            .copied()
            .unwrap_or(IntSize::ZERO);
        if is_vertical_flow {
            sz.w
        } else {
            sz.h
        }
    };

    let labeled_degrees = compute_visible_labeled_degrees(input);
    let cross_pad: Vec<i32> = labeled_degrees
        .iter()
        .map(|&deg| {
            if deg >= 2 {
                i32::try_from(deg.saturating_sub(1).min(3))
                    .unwrap_or(3)
                    .saturating_mul(16)
            } else {
                0
            }
        })
        .collect();

    let (layer_starts, layer_max_extents) =
        compute_layer_axis(input, &layer_extent, &labeled_degrees, is_vertical_flow);

    // 4.7b Layout 2F.3: Brandes–Köpf 4-bias balanced cross-axis coordinate assignment.
    let cross_pos = assign_balanced_cross_coords(&CrossCoordRequest {
        n,
        real_layers: input.real_layers,
        adj: input.adj,
        rev_adj: input.rev_adj,
        cross_extent: &cross_extent,
        node_spacing: input.metrics.node_spacing,
        cross_pad: &cross_pad,
        grid: input.grid,
    });

    // Center each node along its layer's thickness for visual balance.
    let mut layer_pos = vec![0i32; n];
    for (l, members) in input.real_layers.iter().enumerate() {
        for &u in members {
            let slack = layer_max_extents[l].saturating_sub(layer_extent(u));
            let centered = layer_starts[l].saturating_add(slack / 2);
            layer_pos[u] = snap_to_grid(centered, input.grid).max(layer_starts[l]);
        }
    }

    let total_layer_span = input
        .real_layers
        .iter()
        .enumerate()
        .map(|(l, _)| layer_starts[l].saturating_add(layer_max_extents[l]))
        .max()
        .unwrap_or(0);
    let total_cross_span = (0..n)
        .map(|u| cross_pos[u].saturating_add(cross_extent(u)))
        .max()
        .unwrap_or(0);

    let positions = map_canonical_to_flow(input, &layer_pos, &cross_pos, total_layer_span);
    let (comp_w, comp_h) = if is_vertical_flow {
        (total_cross_span, total_layer_span)
    } else {
        (total_layer_span, total_cross_span)
    };

    ComponentPlacement {
        min_id: input.nodes.first().cloned().unwrap_or_default(),
        is_isolated: false,
        size: IntSize::new(comp_w, comp_h),
        positions,
    }
}

fn compute_visible_labeled_degrees(input: &LayeredPlacementInput<'_>) -> Vec<usize> {
    let n = input.nodes.len();
    let id_to_idx: BTreeMap<&str, usize> = input
        .nodes
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut degrees = vec![0usize; n];
    for e in input.lifted_edges {
        let labeled_count = e
            .original_edge_ids
            .iter()
            .filter(|eid| {
                input
                    .scene_edges
                    .get(eid.as_str())
                    .is_some_and(|se| se.label_size.w > 0 && se.label_size.h > 0)
            })
            .count();
        if labeled_count == 0 {
            continue;
        }
        if let Some(&u) = id_to_idx.get(e.from_child.as_str()) {
            degrees[u] = degrees[u].saturating_add(labeled_count);
        }
        if let Some(&v) = id_to_idx.get(e.to_child.as_str()) {
            degrees[v] = degrees[v].saturating_add(labeled_count);
        }
    }
    degrees
}

fn compute_layer_axis<F>(
    input: &LayeredPlacementInput<'_>,
    layer_extent: &F,
    labeled_degrees: &[usize],
    is_vertical_flow: bool,
) -> (Vec<i32>, Vec<i32>)
where
    F: Fn(usize) -> i32,
{
    let num_layers = input.real_layers.len();
    let mut layer_starts: Vec<i32> = vec![0; num_layers];
    let mut layer_max_extents: Vec<i32> = vec![0; num_layers];
    let id_to_idx: BTreeMap<&str, usize> = input
        .nodes
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();

    let mut adj_label_max = vec![0i32; num_layers.saturating_sub(1)];
    let mut adj_labeled_count = vec![0usize; num_layers.saturating_sub(1)];
    let mut long_labeled_gap = vec![false; num_layers.saturating_sub(1)];

    for e in input.lifted_edges {
        let (Some(&u), Some(&v)) = (
            id_to_idx.get(e.from_child.as_str()),
            id_to_idx.get(e.to_child.as_str()),
        ) else {
            continue;
        };
        let lu = input.layer.get(u).copied().unwrap_or(0);
        let lv = input.layer.get(v).copied().unwrap_or(0);
        let (lo, hi) = (lu.min(lv), lu.max(lv));
        if lo == hi {
            continue;
        }
        for orig_id in &e.original_edge_ids {
            let Some(se) = input.scene_edges.get(orig_id) else {
                continue;
            };
            if se.label_size.w <= 0 || se.label_size.h <= 0 {
                continue;
            }
            let axis_len = if is_vertical_flow {
                se.label_size.h
            } else {
                se.label_size.w
            };
            if hi == lo + 1 {
                if let Some(slot) = adj_label_max.get_mut(lo) {
                    *slot = (*slot).max(axis_len);
                }
                if let Some(cnt) = adj_labeled_count.get_mut(lo) {
                    *cnt = cnt.saturating_add(1);
                }
            } else {
                for slot in long_labeled_gap
                    .iter_mut()
                    .take(hi.min(num_layers.saturating_sub(1)))
                    .skip(lo)
                {
                    *slot = true;
                }
            }
        }
    }

    for (l, members) in input.real_layers.iter().enumerate() {
        let max_ext = members.iter().map(|&u| layer_extent(u)).max().unwrap_or(0);
        layer_max_extents[l] = max_ext;
        if l + 1 < num_layers {
            let density = input.gap_edge_counts.get(l).copied().unwrap_or(0);
            let extra = i64::try_from(density)
                .unwrap_or(16)
                .saturating_mul(i64::from(input.metrics.track_spacing));
            let base_plus_density = i64::from(input.metrics.layer_gap_base).saturating_add(extra);

            let adj_cnt = adj_labeled_count.get(l).copied().unwrap_or(0);
            let adj_max = adj_label_max.get(l).copied().unwrap_or(0);
            let mut label_req: i64 = if adj_cnt > 0 {
                let parallel_pad = i64::try_from(adj_cnt.min(3).saturating_sub(1))
                    .unwrap_or(0)
                    .saturating_mul(i64::from(input.metrics.track_spacing));
                i64::from(adj_max)
                    .saturating_add(16)
                    .saturating_add(parallel_pad)
            } else {
                0
            };
            if long_labeled_gap.get(l).copied().unwrap_or(false) {
                label_req = label_req.saturating_add(i64::from(input.metrics.track_spacing));
            }

            let max_hub_deg = members
                .iter()
                .chain(input.real_layers[l + 1].iter())
                .map(|&u| labeled_degrees.get(u).copied().unwrap_or(0))
                .max()
                .unwrap_or(0);
            let hub_extra = if max_hub_deg >= 3 {
                i64::try_from(max_hub_deg.min(6) - 2)
                    .unwrap_or(0)
                    .saturating_mul(i64::from(input.metrics.track_spacing))
            } else {
                0
            };

            let raw_gap_i64 = base_plus_density.max(label_req).saturating_add(hub_extra);
            let raw_gap = i32::try_from(raw_gap_i64.clamp(0, i64::from(i32::MAX / 4)))
                .unwrap_or(i32::MAX / 4);
            let gap = snap_up_to_grid(raw_gap, input.grid).min(input.metrics.layer_gap_max);
            let next_start = i64::from(layer_starts[l])
                .saturating_add(i64::from(max_ext))
                .saturating_add(i64::from(gap));
            let next_i32 =
                i32::try_from(next_start.clamp(0, i64::from(i32::MAX / 4))).unwrap_or(i32::MAX / 4);
            layer_starts[l + 1] = snap_up_to_grid(next_i32, input.grid);
        }
    }

    (layer_starts, layer_max_extents)
}

fn map_canonical_to_flow(
    input: &LayeredPlacementInput<'_>,
    layer_pos: &[i32],
    cross_pos: &[i32],
    total_layer_span: i32,
) -> BTreeMap<String, IntPoint> {
    let mut positions: BTreeMap<String, IntPoint> = BTreeMap::new();
    for (u, node_id) in input.nodes.iter().enumerate() {
        let sz = input
            .child_sizes
            .get(node_id)
            .copied()
            .unwrap_or(IntSize::ZERO);
        let lp = layer_pos[u];
        let cp = cross_pos[u];
        let pt = match input.direction {
            FlowDirection::Lr => IntPoint::new(lp, cp),
            FlowDirection::Tb => IntPoint::new(cp, lp),
            FlowDirection::Rl => IntPoint::new(
                snap_to_grid(
                    total_layer_span.saturating_sub(lp.saturating_add(sz.w)),
                    input.grid,
                )
                .max(0),
                cp,
            ),
            FlowDirection::Bt => IntPoint::new(
                cp,
                snap_to_grid(
                    total_layer_span.saturating_sub(lp.saturating_add(sz.h)),
                    input.grid,
                )
                .max(0),
            ),
        };
        positions.insert(node_id.clone(), pt);
    }
    positions
}
