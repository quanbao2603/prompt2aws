//! P4.2 & P4.3: Eades-Lin-Smyth cycle breaking, DAG orientation, and layer rank assignment.

use std::collections::{BTreeMap, VecDeque};

use crate::hierarchy::{BoundaryFlow, LiftedEdge};
use crate::rank::optimize_layer_ranks;

pub(super) struct OrientedDag {
    pub n: usize,
    pub dag_edge_weights: BTreeMap<(usize, usize), usize>,
    pub adj: Vec<Vec<(usize, usize)>>,
    pub rev_adj: Vec<Vec<(usize, usize)>>,
    pub in_deg: Vec<usize>,
}

pub(super) fn build_oriented_dag(
    nodes: &[String],
    edges: &[&LiftedEdge],
    boundary_flows: &BTreeMap<String, BoundaryFlow>,
) -> OrientedDag {
    let n = nodes.len();
    let id_to_idx: BTreeMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();

    // 4.2 Deterministic Eades-Lin-Smyth cycle breaking (weighted + boundary-anchored).
    let mut raw_edges: Vec<(usize, usize, usize)> = Vec::with_capacity(edges.len());
    for e in edges {
        if let (Some(&u), Some(&v)) = (
            id_to_idx.get(e.from_child.as_str()),
            id_to_idx.get(e.to_child.as_str()),
        ) {
            if u != v {
                raw_edges.push((u, v, e.weight.max(1)));
            }
        }
    }
    raw_edges.sort();

    let node_flows: Vec<BoundaryFlow> = nodes
        .iter()
        .map(|id| boundary_flows.get(id.as_str()).copied().unwrap_or_default())
        .collect();
    let linear_order = eades_lin_smyth_order(n, &raw_edges, &node_flows);
    let mut rank_pos = vec![0usize; n];
    for (pos, &node_idx) in linear_order.iter().enumerate() {
        rank_pos[node_idx] = pos;
    }

    // Orient all edges forward along `linear_order` (reversing feedback edges), merging parallel DAG edges.
    let mut dag_edge_weights: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for &(u, v, w) in &raw_edges {
        let (a, b) = if rank_pos[u] < rank_pos[v] {
            (u, v)
        } else {
            (v, u)
        };
        *dag_edge_weights.entry((a, b)).or_insert(0) += w;
    }

    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    let mut rev_adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    let mut in_deg = vec![0usize; n];
    for (&(u, v), &w) in &dag_edge_weights {
        adj[u].push((v, w));
        rev_adj[v].push((u, w));
        in_deg[v] += 1;
    }

    OrientedDag {
        n,
        dag_edge_weights,
        adj,
        rev_adj,
        in_deg,
    }
}

pub(super) fn assign_layers(dag: &OrientedDag) -> Vec<usize> {
    let n = dag.n;
    // 4.3 Layer assignment: longest path from sources + pull source-only nodes closer to targets.
    let mut layer = vec![0usize; n];
    let mut queue: VecDeque<usize> = VecDeque::new();
    let mut rem_in = dag.in_deg.clone();
    for (u, &deg) in rem_in.iter().enumerate() {
        if deg == 0 {
            queue.push_back(u);
        }
    }
    while let Some(u) = queue.pop_front() {
        for &(v, _) in &dag.adj[u] {
            if layer[v] < layer[u] + 1 {
                layer[v] = layer[u] + 1;
            }
            rem_in[v] = rem_in[v].saturating_sub(1);
            if rem_in[v] == 0 {
                queue.push_back(v);
            }
        }
    }
    // Pull pure sources closer to their earliest target layer to reduce long spans.
    for u in 0..n {
        if dag.in_deg[u] == 0 && !dag.adj[u].is_empty() {
            if let Some(min_target_layer) = dag.adj[u].iter().map(|&(v, _)| layer[v]).min() {
                if min_target_layer > 0 {
                    layer[u] = min_target_layer - 1;
                }
            }
        }
    }

    // 4.3b Layout 2F.2: deterministic minimum-edge-span rank tightening.
    optimize_layer_ranks(n, &dag.adj, &dag.rev_adj, &mut layer);
    layer
}

/// Deterministic Eades-Lin-Smyth greedy heuristic for minimum feedback arc set,
/// keeping acyclic Steps 1 & 2 intact and anchoring Step 3 cycle breaking on external
/// boundary entry/exit flows.
fn eades_lin_smyth_order(
    n: usize,
    edges: &[(usize, usize, usize)],
    boundary_flows: &[BoundaryFlow],
) -> Vec<usize> {
    let mut active = vec![true; n];
    let mut remaining = n;
    let mut s1 = Vec::with_capacity(n);
    let mut s2 = Vec::with_capacity(n);

    while remaining > 0 {
        let mut in_w = vec![0i64; n];
        let mut out_w = vec![0i64; n];
        for &(u, v, w) in edges {
            if active[u] && active[v] {
                out_w[u] += w as i64;
                in_w[v] += w as i64;
            }
        }

        // Remove all sinks (out_w == 0), deterministic by ascending node index.
        let mut removed_any = false;
        for u in 0..n {
            if active[u] && out_w[u] == 0 {
                active[u] = false;
                remaining -= 1;
                s2.push(u);
                removed_any = true;
            }
        }
        if removed_any {
            continue;
        }

        // Remove all sources (in_w == 0), deterministic by ascending node index.
        for u in 0..n {
            if active[u] && in_w[u] == 0 {
                active[u] = false;
                remaining -= 1;
                s1.push(u);
                removed_any = true;
            }
        }
        if removed_any {
            continue;
        }

        // Step 3 (cycle-breaking only): anchor pure boundary entries to s1 (left) and
        // pure boundary exits to s2 (right), breaking remaining ties by signed boundary delta.
        if let Some((u, to_s1)) = pick_cycle_breaker(&active, &in_w, &out_w, boundary_flows) {
            active[u] = false;
            remaining -= 1;
            if to_s1 {
                s1.push(u);
            } else {
                s2.push(u);
            }
        } else {
            break;
        }
    }

    s2.reverse();
    s1.extend(s2);
    s1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CycleBreakerKey {
    tier: u8,
    primary: i64,
    prefer_entry: u8,
    internal_balance: i64,
    b_delta: i64,
}

fn cycle_breaker_key(
    in_weight: i64,
    out_weight: i64,
    flow: BoundaryFlow,
) -> (CycleBreakerKey, bool) {
    let bin = i64::try_from(flow.incoming).unwrap_or(i64::MAX / 4);
    let bout = i64::try_from(flow.outgoing).unwrap_or(i64::MAX / 4);
    let b_delta = bin.saturating_sub(bout);
    let out_minus_in = out_weight.saturating_sub(in_weight);
    let in_minus_out = in_weight.saturating_sub(out_weight);

    if bin > 0 && bout == 0 {
        (
            CycleBreakerKey {
                tier: 3,
                primary: bin,
                prefer_entry: 1,
                internal_balance: out_minus_in,
                b_delta,
            },
            true,
        )
    } else if bout > 0 && bin == 0 {
        (
            CycleBreakerKey {
                tier: 2,
                primary: bout,
                prefer_entry: 0,
                internal_balance: in_minus_out,
                b_delta,
            },
            false,
        )
    } else if b_delta != 0 {
        let to_s1 = b_delta > 0;
        let mag = i64::try_from(b_delta.unsigned_abs()).unwrap_or(i64::MAX / 4);
        let internal_balance = if to_s1 { out_minus_in } else { in_minus_out };
        (
            CycleBreakerKey {
                tier: 1,
                primary: mag,
                prefer_entry: u8::from(to_s1),
                internal_balance,
                b_delta,
            },
            to_s1,
        )
    } else {
        (
            CycleBreakerKey {
                tier: 0,
                primary: out_minus_in,
                prefer_entry: 1,
                internal_balance: 0,
                b_delta: 0,
            },
            true,
        )
    }
}

fn pick_cycle_breaker(
    active: &[bool],
    in_w: &[i64],
    out_w: &[i64],
    boundary_flows: &[BoundaryFlow],
) -> Option<(usize, bool)> {
    let mut best: Option<(CycleBreakerKey, usize, bool)> = None;
    for (u, &is_active) in active.iter().enumerate() {
        if !is_active {
            continue;
        }
        let flow = boundary_flows.get(u).copied().unwrap_or_default();
        let (key, to_s1) = cycle_breaker_key(in_w[u], out_w[u], flow);
        if best.is_none_or(|(best_key, _, _)| key > best_key) {
            best = Some((key, u, to_s1));
        }
    }
    best.map(|(_, u, to_s1)| (u, to_s1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eades_lin_smyth_preserves_acyclic_steps_and_anchors_cyclic_boundary_flow() {
        // Acyclic chain 0 -> 1 -> 2 must ignore Step 3 boundary hints (Steps 1 & 2 untouched).
        let dag_edges = vec![(0, 1, 1), (1, 2, 1)];
        let misleading_flows = vec![
            BoundaryFlow {
                incoming: 0,
                outgoing: 5,
            },
            BoundaryFlow::default(),
            BoundaryFlow {
                incoming: 5,
                outgoing: 0,
            },
        ];
        assert_eq!(
            eades_lin_smyth_order(3, &dag_edges, &misleading_flows),
            vec![0, 1, 2]
        );

        // Cyclic 2-node pair: 0 (Observability) -> 1 (Orchestration) w=1, 1 -> 0 w=2.
        // Without boundary anchoring, Step 3 flips to [1, 0].
        let cyclic_pair = vec![(0, 1, 1), (1, 0, 2)];
        assert_eq!(
            eades_lin_smyth_order(2, &cyclic_pair, &[BoundaryFlow::default(); 2]),
            vec![1, 0]
        );

        // With pure boundary exit on 1 (Orchestration -> GitHub), Step 3 orders [0, 1].
        let pure_exit_flows = vec![
            BoundaryFlow::default(),
            BoundaryFlow {
                incoming: 0,
                outgoing: 2,
            },
        ];
        assert_eq!(
            eades_lin_smyth_order(2, &cyclic_pair, &pure_exit_flows),
            vec![0, 1]
        );

        // Even with mixed IAM entry (incoming=1) + 2 GitHub exits (outgoing=2), net exit keeps [0, 1].
        let mixed_exit_flows = vec![
            BoundaryFlow::default(),
            BoundaryFlow {
                incoming: 1,
                outgoing: 2,
            },
        ];
        assert_eq!(
            eades_lin_smyth_order(2, &cyclic_pair, &mixed_exit_flows),
            vec![0, 1]
        );

        // 4-node cycle: cw_logs(0) -> cw_alarm(1) -> eventbridge(2) -> orchestrator(3) -> cw_logs(0) (w=2).
        let four_cycle = vec![(0, 1, 1), (1, 2, 1), (2, 3, 1), (3, 0, 2)];
        let four_flows = vec![
            BoundaryFlow::default(),
            BoundaryFlow::default(),
            BoundaryFlow::default(),
            BoundaryFlow {
                incoming: 1,
                outgoing: 2,
            },
        ];
        assert_eq!(
            eades_lin_smyth_order(4, &four_cycle, &four_flows),
            vec![0, 1, 2, 3]
        );
    }
}
