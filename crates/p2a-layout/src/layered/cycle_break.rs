//! P4.2 & P4.3: Eades-Lin-Smyth cycle breaking, DAG orientation, and layer rank assignment.

use std::collections::{BTreeMap, VecDeque};

use crate::hierarchy::LiftedEdge;
use crate::rank::optimize_layer_ranks;

pub(super) struct OrientedDag {
    pub n: usize,
    pub dag_edge_weights: BTreeMap<(usize, usize), usize>,
    pub adj: Vec<Vec<(usize, usize)>>,
    pub rev_adj: Vec<Vec<(usize, usize)>>,
    pub in_deg: Vec<usize>,
}

pub(super) fn build_oriented_dag(nodes: &[String], edges: &[&LiftedEdge]) -> OrientedDag {
    let n = nodes.len();
    let id_to_idx: BTreeMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();

    // 4.2 Deterministic Eades-Lin-Smyth cycle breaking (weighted).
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

    let linear_order = eades_lin_smyth_order(n, &raw_edges);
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

/// Deterministic Eades-Lin-Smyth greedy heuristic for minimum feedback arc set.
fn eades_lin_smyth_order(n: usize, edges: &[(usize, usize, usize)]) -> Vec<usize> {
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

        // Pick active vertex maximizing (out_w - in_w), tie-break by smallest index.
        let mut best_u: Option<usize> = None;
        let mut best_diff = i64::MIN;
        for u in 0..n {
            if active[u] {
                let diff = out_w[u] - in_w[u];
                if best_u.is_none() || diff > best_diff {
                    best_u = Some(u);
                    best_diff = diff;
                }
            }
        }
        if let Some(u) = best_u {
            active[u] = false;
            remaining -= 1;
            s1.push(u);
        } else {
            break;
        }
    }

    s2.reverse();
    s1.extend(s2);
    s1
}
