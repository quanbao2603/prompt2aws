//! Layout `2F.3`: Brandes–Köpf inspired 4-bias balanced cross-axis coordinate assignment.
//!
//! Pure integer math, zero floats, zero `HashMap`: aligns straight node chains across
//! layers by averaging the middle two of four directional compaction biases
//! (`UpperLeft`, `LowerLeft`, `UpperRight`, `LowerRight`) while strictly guaranteeing
//! zero sibling overlap inside every layer.

use crate::geometry::{snap_to_grid, snap_up_to_grid};

/// Computes balanced, non-overlapping cross-axis coordinates for all real nodes across layers.
#[allow(clippy::too_many_arguments)]
pub fn assign_balanced_cross_coords<F>(
    n: usize,
    real_layers: &[Vec<usize>],
    adj: &[Vec<(usize, usize)>],
    rev_adj: &[Vec<(usize, usize)>],
    cross_extent: &F,
    node_spacing: i32,
    grid: i32,
) -> Vec<i32>
where
    F: Fn(usize) -> i32,
{
    if n == 0 || real_layers.is_empty() {
        return Vec::new();
    }

    let ul = compute_biased_layout(
        n,
        real_layers,
        rev_adj,
        cross_extent,
        node_spacing,
        grid,
        true,
        true,
    );
    let ll = compute_biased_layout(
        n,
        real_layers,
        rev_adj,
        cross_extent,
        node_spacing,
        grid,
        true,
        false,
    );
    let ur = compute_biased_layout(
        n,
        real_layers,
        adj,
        cross_extent,
        node_spacing,
        grid,
        false,
        true,
    );
    let lr = compute_biased_layout(
        n,
        real_layers,
        adj,
        cross_extent,
        node_spacing,
        grid,
        false,
        false,
    );

    let mut biases = [ul, ll, ur, lr];
    // Align all 4 biases to start at 0 before balancing.
    for b in &mut biases {
        let min_v = b.iter().copied().min().unwrap_or(0);
        for v in b.iter_mut() {
            *v = v.saturating_sub(min_v);
        }
    }

    // Brandes–Köpf balancing: average the 2 middle coordinates per node.
    let mut balanced = vec![0i32; n];
    for u in 0..n {
        let mut vals = [biases[0][u], biases[1][u], biases[2][u], biases[3][u]];
        vals.sort_unstable();
        let mid_avg = vals[1].saturating_add(vals[2]) / 2;
        balanced[u] = snap_to_grid(mid_avg, grid);
    }

    // Enforce strict non-overlap invariant inside every layer after balancing.
    for members in real_layers {
        let mut min_cursor = i32::MIN;
        for &u in members {
            let ext = cross_extent(u);
            let pos = if min_cursor == i32::MIN {
                balanced[u]
            } else {
                balanced[u].max(min_cursor)
            };
            let snapped = snap_up_to_grid(pos, grid);
            balanced[u] = snapped;
            min_cursor = snap_up_to_grid(
                snapped.saturating_add(ext).saturating_add(node_spacing),
                grid,
            );
        }
    }

    // Normalize global minimum to 0.
    let min_cross = balanced.iter().copied().min().unwrap_or(0);
    for c in &mut balanced {
        *c = c.saturating_sub(min_cross);
    }
    balanced
}

#[allow(clippy::too_many_arguments)]
fn compute_biased_layout<F>(
    n: usize,
    real_layers: &[Vec<usize>],
    neighbors: &[Vec<(usize, usize)>],
    cross_extent: &F,
    node_spacing: i32,
    grid: i32,
    forward_layers: bool,
    top_down: bool,
) -> Vec<i32>
where
    F: Fn(usize) -> i32,
{
    let mut pos = vec![0i32; n];
    // Initial compact packing per layer.
    for members in real_layers {
        let mut cursor = 0i32;
        for &u in members {
            pos[u] = cursor;
            cursor = snap_up_to_grid(
                cursor
                    .saturating_add(cross_extent(u))
                    .saturating_add(node_spacing),
                grid,
            );
        }
    }

    let num_layers = real_layers.len();
    let layer_iter: Vec<usize> = if forward_layers {
        (1..num_layers).collect()
    } else {
        (0..num_layers.saturating_sub(1)).rev().collect()
    };

    for l in layer_iter {
        let members = &real_layers[l];
        if members.is_empty() {
            continue;
        }
        let mut desired: Vec<i32> = Vec::with_capacity(members.len());
        for &u in members {
            let mut centers: Vec<i32> = neighbors[u]
                .iter()
                .map(|&(nb, _)| pos[nb].saturating_add(cross_extent(nb) / 2))
                .collect();
            if centers.is_empty() {
                desired.push(pos[u]);
            } else {
                centers.sort_unstable();
                let pick = if top_down {
                    centers[(centers.len() - 1) / 2]
                } else {
                    centers[centers.len() / 2]
                };
                desired.push(snap_to_grid(pick.saturating_sub(cross_extent(u) / 2), grid));
            }
        }

        if top_down {
            let mut cursor = i32::MIN;
            for (i, &u) in members.iter().enumerate() {
                let target = if cursor == i32::MIN {
                    desired[i]
                } else {
                    desired[i].max(cursor)
                };
                let snapped = snap_up_to_grid(target, grid);
                pos[u] = snapped;
                cursor = snap_up_to_grid(
                    snapped
                        .saturating_add(cross_extent(u))
                        .saturating_add(node_spacing),
                    grid,
                );
            }
        } else {
            let mut next_upper = i32::MAX;
            for i in (0..members.len()).rev() {
                let u = members[i];
                let ext = cross_extent(u);
                let max_start = if next_upper == i32::MAX {
                    desired[i]
                } else {
                    desired[i].min(next_upper.saturating_sub(ext).saturating_sub(node_spacing))
                };
                let snapped = snap_to_grid(max_start, grid);
                pos[u] = snapped;
                next_upper = snapped;
            }
        }
    }
    pos
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balanced_cross_coords_aligns_chain_and_prevents_overlaps() {
        // Linear chain 0 -> 1 -> 2, plus sibling 3 below 1
        let layers = vec![vec![0], vec![1, 3], vec![2]];
        let adj = vec![vec![(1, 1)], vec![(2, 1)], vec![], vec![]];
        let rev_adj = vec![vec![], vec![(0, 1)], vec![(1, 1)], vec![]];
        let coords = assign_balanced_cross_coords(4, &layers, &adj, &rev_adj, &|_| 64, 24, 8);
        assert_eq!(coords[0], coords[1]);
        assert_eq!(coords[1], coords[2]);
        assert!(coords[3] >= coords[1] + 64 + 24);
    }
}
