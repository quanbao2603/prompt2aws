//! Layout `2F.3`: Brandes–Köpf inspired 4-bias balanced cross-axis coordinate assignment.
//!
//! Pure integer math, zero floats, zero `HashMap`: aligns straight node chains across
//! layers by averaging the middle two of four directional compaction biases
//! (`UpperLeft`, `LowerLeft`, `UpperRight`, `LowerRight`) while strictly guaranteeing
//! zero sibling overlap inside every layer.

use crate::geometry::{snap_to_grid, snap_up_to_grid};

/// Parameters for balanced cross-axis coordinate assignment across real layers.
#[derive(Debug)]
pub struct CrossCoordRequest<'a, F> {
    pub n: usize,
    pub real_layers: &'a [Vec<usize>],
    pub adj: &'a [Vec<(usize, usize)>],
    pub rev_adj: &'a [Vec<(usize, usize)>],
    pub cross_extent: &'a F,
    pub node_spacing: i32,
    pub cross_pad: &'a [i32],
    pub grid: i32,
}

impl<F> CrossCoordRequest<'_, F> {
    fn gap_between(&self, a: usize, b: usize) -> i32 {
        let pa = self.cross_pad.get(a).copied().unwrap_or(0);
        let pb = self.cross_pad.get(b).copied().unwrap_or(0);
        self.node_spacing.saturating_add(pa.max(pb))
    }
}

struct BiasedLayoutPass<'a, F> {
    n: usize,
    real_layers: &'a [Vec<usize>],
    neighbors: &'a [Vec<(usize, usize)>],
    cross_extent: &'a F,
    node_spacing: i32,
    cross_pad: &'a [i32],
    grid: i32,
    forward_layers: bool,
    top_down: bool,
}

impl<F> BiasedLayoutPass<'_, F> {
    fn gap_between(&self, a: usize, b: usize) -> i32 {
        let pa = self.cross_pad.get(a).copied().unwrap_or(0);
        let pb = self.cross_pad.get(b).copied().unwrap_or(0);
        self.node_spacing.saturating_add(pa.max(pb))
    }
}

/// Computes balanced, non-overlapping cross-axis coordinates for all real nodes across layers.
pub fn assign_balanced_cross_coords<F>(req: &CrossCoordRequest<'_, F>) -> Vec<i32>
where
    F: Fn(usize) -> i32,
{
    if req.n == 0 || req.real_layers.is_empty() {
        return Vec::new();
    }

    let ul = compute_biased_layout(&BiasedLayoutPass {
        n: req.n,
        real_layers: req.real_layers,
        neighbors: req.rev_adj,
        cross_extent: req.cross_extent,
        node_spacing: req.node_spacing,
        cross_pad: req.cross_pad,
        grid: req.grid,
        forward_layers: true,
        top_down: true,
    });
    let ll = compute_biased_layout(&BiasedLayoutPass {
        n: req.n,
        real_layers: req.real_layers,
        neighbors: req.rev_adj,
        cross_extent: req.cross_extent,
        node_spacing: req.node_spacing,
        cross_pad: req.cross_pad,
        grid: req.grid,
        forward_layers: true,
        top_down: false,
    });
    let ur = compute_biased_layout(&BiasedLayoutPass {
        n: req.n,
        real_layers: req.real_layers,
        neighbors: req.adj,
        cross_extent: req.cross_extent,
        node_spacing: req.node_spacing,
        cross_pad: req.cross_pad,
        grid: req.grid,
        forward_layers: false,
        top_down: true,
    });
    let lr = compute_biased_layout(&BiasedLayoutPass {
        n: req.n,
        real_layers: req.real_layers,
        neighbors: req.adj,
        cross_extent: req.cross_extent,
        node_spacing: req.node_spacing,
        cross_pad: req.cross_pad,
        grid: req.grid,
        forward_layers: false,
        top_down: false,
    });

    let mut biases = [ul, ll, ur, lr];
    // Align all 4 biases to start at 0 before balancing.
    for b in &mut biases {
        let min_v = b.iter().copied().min().unwrap_or(0);
        for v in b.iter_mut() {
            *v = v.saturating_sub(min_v);
        }
    }

    // Brandes–Köpf balancing: average the 2 middle coordinates per node.
    let mut balanced = vec![0i32; req.n];
    for u in 0..req.n {
        let mut vals = [biases[0][u], biases[1][u], biases[2][u], biases[3][u]];
        vals.sort_unstable();
        let mid_avg = vals[1].saturating_add(vals[2]) / 2;
        balanced[u] = snap_to_grid(mid_avg, req.grid);
    }

    // Enforce strict non-overlap invariant inside every layer after balancing.
    for members in req.real_layers {
        let mut min_cursor = i32::MIN;
        for (idx, &u) in members.iter().enumerate() {
            let ext = (req.cross_extent)(u);
            let pos = if min_cursor == i32::MIN {
                balanced[u]
            } else {
                balanced[u].max(min_cursor)
            };
            let snapped = snap_up_to_grid(pos, req.grid);
            balanced[u] = snapped;
            let gap = members
                .get(idx + 1)
                .map_or(req.node_spacing, |&next_u| req.gap_between(u, next_u));
            min_cursor = snap_up_to_grid(snapped.saturating_add(ext).saturating_add(gap), req.grid);
        }
    }

    // Normalize global minimum to 0.
    let min_cross = balanced.iter().copied().min().unwrap_or(0);
    for c in &mut balanced {
        *c = c.saturating_sub(min_cross);
    }
    balanced
}

fn compute_biased_layout<F>(pass: &BiasedLayoutPass<'_, F>) -> Vec<i32>
where
    F: Fn(usize) -> i32,
{
    let mut pos = vec![0i32; pass.n];
    // Initial compact packing per layer.
    for members in pass.real_layers {
        let mut cursor = 0i32;
        for (idx, &u) in members.iter().enumerate() {
            pos[u] = cursor;
            let gap = members
                .get(idx + 1)
                .map_or(pass.node_spacing, |&next_u| pass.gap_between(u, next_u));
            cursor = snap_up_to_grid(
                cursor
                    .saturating_add((pass.cross_extent)(u))
                    .saturating_add(gap),
                pass.grid,
            );
        }
    }

    let num_layers = pass.real_layers.len();
    let layer_iter: Vec<usize> = if pass.forward_layers {
        (1..num_layers).collect()
    } else {
        (0..num_layers.saturating_sub(1)).rev().collect()
    };

    for l in layer_iter {
        let members = &pass.real_layers[l];
        if members.is_empty() {
            continue;
        }
        let mut desired: Vec<i32> = Vec::with_capacity(members.len());
        for &u in members {
            let mut centers: Vec<i32> = pass.neighbors[u]
                .iter()
                .map(|&(nb, _)| pos[nb].saturating_add((pass.cross_extent)(nb) / 2))
                .collect();
            if centers.is_empty() {
                desired.push(pos[u]);
            } else {
                centers.sort_unstable();
                let pick = if pass.top_down {
                    centers[(centers.len() - 1) / 2]
                } else {
                    centers[centers.len() / 2]
                };
                desired.push(snap_to_grid(
                    pick.saturating_sub((pass.cross_extent)(u) / 2),
                    pass.grid,
                ));
            }
        }

        if pass.top_down {
            let mut cursor = i32::MIN;
            for (i, &u) in members.iter().enumerate() {
                let target = if cursor == i32::MIN {
                    desired[i]
                } else {
                    desired[i].max(cursor)
                };
                let snapped = snap_up_to_grid(target, pass.grid);
                pos[u] = snapped;
                let gap = members
                    .get(i + 1)
                    .map_or(pass.node_spacing, |&next_u| pass.gap_between(u, next_u));
                cursor = snap_up_to_grid(
                    snapped
                        .saturating_add((pass.cross_extent)(u))
                        .saturating_add(gap),
                    pass.grid,
                );
            }
        } else {
            let mut next_upper = i32::MAX;
            for i in (0..members.len()).rev() {
                let u = members[i];
                let ext = (pass.cross_extent)(u);
                let max_start = if next_upper == i32::MAX {
                    desired[i]
                } else {
                    let gap = pass.gap_between(u, members[i + 1]);
                    desired[i].min(next_upper.saturating_sub(ext).saturating_sub(gap))
                };
                let snapped = snap_to_grid(max_start, pass.grid);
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
        let extent = |_| 64;
        let coords = assign_balanced_cross_coords(&CrossCoordRequest {
            n: 4,
            real_layers: &layers,
            adj: &adj,
            rev_adj: &rev_adj,
            cross_extent: &extent,
            node_spacing: 24,
            cross_pad: &[],
            grid: 8,
        });
        assert_eq!(coords[0], coords[1]);
        assert_eq!(coords[1], coords[2]);
        assert!(coords[3] >= coords[1] + 64 + 24);
    }
}
