//! P4.6–P4.8: Layer-axis & balanced cross-axis coordinate assignment and flow-direction mapping.

use std::collections::BTreeMap;

use p2a_schema::FlowDirection;

use crate::geometry::{snap_to_grid, snap_up_to_grid, IntPoint, IntSize};
use crate::metrics::LayoutMetrics;
use crate::place::{assign_balanced_cross_coords, CrossCoordRequest};

use super::ComponentPlacement;

pub(super) struct LayeredPlacementInput<'a> {
    pub nodes: &'a [String],
    pub child_sizes: &'a BTreeMap<String, IntSize>,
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

    let (layer_starts, layer_max_extents) = compute_layer_axis(input, &layer_extent);

    // 4.7b Layout 2F.3: Brandes–Köpf 4-bias balanced cross-axis coordinate assignment.
    let cross_pos = assign_balanced_cross_coords(&CrossCoordRequest {
        n,
        real_layers: input.real_layers,
        adj: input.adj,
        rev_adj: input.rev_adj,
        cross_extent: &cross_extent,
        node_spacing: input.metrics.node_spacing,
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

fn compute_layer_axis<F>(
    input: &LayeredPlacementInput<'_>,
    layer_extent: &F,
) -> (Vec<i32>, Vec<i32>)
where
    F: Fn(usize) -> i32,
{
    let num_layers = input.real_layers.len();
    let mut layer_starts: Vec<i32> = vec![0; num_layers];
    let mut layer_max_extents: Vec<i32> = vec![0; num_layers];

    for (l, members) in input.real_layers.iter().enumerate() {
        let max_ext = members.iter().map(|&u| layer_extent(u)).max().unwrap_or(0);
        layer_max_extents[l] = max_ext;
        if l + 1 < num_layers {
            let density = input.gap_edge_counts.get(l).copied().unwrap_or(0);
            let extra = i32::try_from(density)
                .unwrap_or(16)
                .saturating_mul(input.metrics.track_spacing);
            let gap = snap_up_to_grid(
                input
                    .metrics
                    .layer_gap_base
                    .saturating_add(extra)
                    .min(input.metrics.layer_gap_max),
                input.grid,
            );
            layer_starts[l + 1] = snap_up_to_grid(
                layer_starts[l].saturating_add(max_ext).saturating_add(gap),
                input.grid,
            );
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
