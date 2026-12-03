//! Layout `2F.2`: Deterministic minimum-edge-span layer assignment (simplex-style rank tightening).
//!
//! Pure integer math, zero floats, zero `HashMap`: monotonically reduces or preserves
//! total weighted edge span `sum(w_uv * (layer[v] - layer[u]))` while strictly maintaining
//! DAG feasibility (`layer[v] >= layer[u] + 1` for every directed edge `(u, v)`).

const MAX_TIGHTEN_PASSES: usize = 16;

/// Optimizes an initial feasible layer assignment `layer` to minimize total weighted edge span.
pub fn optimize_layer_ranks(
    n: usize,
    adj: &[Vec<(usize, usize)>],
    rev_adj: &[Vec<(usize, usize)>],
    layer: &mut [usize],
) {
    if n <= 1 || layer.len() != n {
        return;
    }

    for _pass in 0..MAX_TIGHTEN_PASSES {
        let mut changed = false;
        let max_layer = layer.iter().copied().max().unwrap_or(0);

        for u in 0..n {
            let in_weight: usize = rev_adj[u].iter().map(|&(_, w)| w).sum();
            let out_weight: usize = adj[u].iter().map(|&(_, w)| w).sum();
            if in_weight == 0 && out_weight == 0 {
                continue;
            }

            let lo = rev_adj[u]
                .iter()
                .map(|&(p, _)| layer[p].saturating_add(1))
                .max()
                .unwrap_or(0);
            let hi = adj[u]
                .iter()
                .map(|&(s, _)| layer[s].saturating_sub(1))
                .min()
                .unwrap_or(max_layer);

            if lo > hi {
                continue;
            }

            let cur = layer[u];
            // Moving u toward `hi` decreases span by (out_weight - in_weight) per unit;
            // moving u toward `lo` decreases span by (in_weight - out_weight) per unit.
            let target = if out_weight > in_weight {
                hi
            } else if in_weight > out_weight {
                lo
            } else {
                cur.clamp(lo, hi)
            };

            if target != cur {
                layer[u] = target;
                changed = true;
            }
        }

        if !changed {
            break;
        }
    }

    // Normalize minimum rank back to 0 so no empty leading layers exist.
    let min_layer = layer.iter().copied().min().unwrap_or(0);
    if min_layer > 0 {
        for slot in layer.iter_mut() {
            *slot = slot.saturating_sub(min_layer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optimize_layer_ranks_tightens_long_edge_spans_deterministically() {
        // 0 -> 1 -> 2 -> 3, plus 4 -> 3 (initially 4 is at layer 0, span=3 -> tightened to layer 2, span=1)
        let adj = vec![
            vec![(1, 1)],
            vec![(2, 1)],
            vec![(3, 1)],
            vec![],
            vec![(3, 1)],
        ];
        let rev_adj = vec![
            vec![],
            vec![(0, 1)],
            vec![(1, 1)],
            vec![(2, 1), (4, 1)],
            vec![],
        ];
        let mut layer = vec![0, 1, 2, 3, 0];
        optimize_layer_ranks(5, &adj, &rev_adj, &mut layer);
        assert_eq!(layer[4], 2);
        for (u, nbrs) in adj.iter().enumerate() {
            for &(v, _) in nbrs {
                assert!(layer[v] > layer[u]);
            }
        }
    }
}
