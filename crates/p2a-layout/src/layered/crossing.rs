//! P4.4 & P4.5: Virtual dummy-node insertion and deterministic crossing reduction.

use std::collections::BTreeMap;

use crate::error::LayoutError;
use crate::limits::CancelGuard;

pub(super) struct VirtualLayers {
    pub orders: Vec<Vec<usize>>,
    pub v_out: Vec<Vec<(usize, usize)>>,
    pub v_in: Vec<Vec<(usize, usize)>>,
    pub gap_edge_counts: Vec<usize>,
}

pub(super) fn build_virtual_layers(
    n: usize,
    dag_edge_weights: &BTreeMap<(usize, usize), usize>,
    layer: &[usize],
) -> VirtualLayers {
    let num_layers = layer.iter().copied().max().unwrap_or(0) + 1;
    let mut layer_nodes: Vec<Vec<usize>> = vec![Vec::new(); num_layers];
    for (u, &l) in layer.iter().enumerate() {
        layer_nodes[l].push(u);
    }

    let mut total_virtual = n;
    let mut v_out: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    let mut v_in: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    let mut gap_edge_counts: Vec<usize> = vec![0usize; num_layers.saturating_sub(1)];

    for (&(u, v), &w) in dag_edge_weights {
        let lu = layer[u];
        let lv = layer[v];
        if lv <= lu {
            continue;
        }
        for count in gap_edge_counts.iter_mut().take(lv).skip(lu) {
            *count += w;
        }
        if lv == lu + 1 {
            v_out[u].push((v, w));
            v_in[v].push((u, w));
        } else {
            let mut prev = u;
            for layer_slot in layer_nodes.iter_mut().take(lv).skip(lu + 1) {
                let dummy_idx = total_virtual;
                total_virtual += 1;
                v_out.push(Vec::new());
                v_in.push(Vec::new());
                layer_slot.push(dummy_idx);
                v_out[prev].push((dummy_idx, w));
                v_in[dummy_idx].push((prev, w));
                prev = dummy_idx;
            }
            v_out[prev].push((v, w));
            v_in[v].push((prev, w));
        }
    }

    VirtualLayers {
        orders: layer_nodes,
        v_out,
        v_in,
        gap_edge_counts,
    }
}

pub(super) fn reduce_crossings(
    vl: &mut VirtualLayers,
    max_crossing_sweeps: usize,
    cancel: &CancelGuard<'_>,
) -> Result<(Vec<Vec<usize>>, usize), LayoutError> {
    let num_layers = vl.orders.len();
    let mut best_orders = vl.orders.clone();
    let mut best_crossings = count_all_crossings(&vl.orders, &vl.v_out);
    let mut sweeps_run = 0usize;

    for sweep in 0..max_crossing_sweeps {
        cancel.check()?;
        sweeps_run += 1;
        if best_crossings == 0 {
            break;
        }
        if sweep % 2 == 0 {
            for l in 1..num_layers {
                reorder_layer_by_neighbors(&mut vl.orders, l, l - 1, &vl.v_in);
                transpose_layer(&mut vl.orders, l, &vl.v_in, &vl.v_out);
            }
        } else {
            for l in (0..num_layers.saturating_sub(1)).rev() {
                reorder_layer_by_neighbors(&mut vl.orders, l, l + 1, &vl.v_out);
                transpose_layer(&mut vl.orders, l, &vl.v_in, &vl.v_out);
            }
        }
        let crossings = count_all_crossings(&vl.orders, &vl.v_out);
        if crossings < best_crossings {
            best_crossings = crossings;
            best_orders = vl.orders.clone();
        }
    }

    Ok((best_orders, sweeps_run))
}

fn reorder_layer_by_neighbors(
    orders: &mut [Vec<usize>],
    target_layer: usize,
    ref_layer: usize,
    neighbor_list: &[Vec<(usize, usize)>],
) {
    let mut ref_pos: BTreeMap<usize, usize> = BTreeMap::new();
    for (idx, &v) in orders[ref_layer].iter().enumerate() {
        ref_pos.insert(v, idx);
    }

    let mut keyed: Vec<(i64, i64, usize, usize)> = Vec::with_capacity(orders[target_layer].len());
    for (cur_idx, &u) in orders[target_layer].iter().enumerate() {
        let mut positions: Vec<usize> = Vec::new();
        let mut weighted_sum: i64 = 0;
        let mut total_w: i64 = 0;
        for &(nb, w) in &neighbor_list[u] {
            if let Some(&p) = ref_pos.get(&nb) {
                for _ in 0..w.min(8) {
                    positions.push(p);
                }
                weighted_sum += (p as i64) * (w as i64) * 1000;
                total_w += w as i64;
            }
        }
        let (median_key, bary_key) = if positions.is_empty() {
            ((cur_idx as i64) * 1000, (cur_idx as i64) * 1000)
        } else {
            positions.sort_unstable();
            let len = positions.len();
            let med = if len % 2 == 1 {
                (positions[len / 2] as i64) * 1000
            } else {
                ((positions[len / 2 - 1] + positions[len / 2]) as i64) * 500
            };
            let bary = if total_w > 0 {
                weighted_sum / total_w
            } else {
                med
            };
            (med, bary)
        };
        keyed.push((median_key, bary_key, u, cur_idx));
    }

    keyed.sort_unstable();
    orders[target_layer] = keyed.into_iter().map(|(_, _, u, _)| u).collect();
}

fn transpose_layer(
    orders: &mut [Vec<usize>],
    layer_idx: usize,
    v_in: &[Vec<(usize, usize)>],
    v_out: &[Vec<(usize, usize)>],
) {
    let len = orders[layer_idx].len();
    if !(2..=48).contains(&len) {
        return;
    }
    let incident_edges: usize = orders[layer_idx]
        .iter()
        .map(|&u| v_in[u].len() + v_out[u].len())
        .sum();
    if incident_edges > 256 {
        return;
    }
    let mut improved = true;
    let mut rounds = 0usize;
    while improved && rounds < 4 {
        improved = false;
        rounds += 1;
        for i in 0..(len - 1) {
            let before = local_layer_crossings(orders, layer_idx, v_in, v_out);
            orders[layer_idx].swap(i, i + 1);
            let after = local_layer_crossings(orders, layer_idx, v_in, v_out);
            if after < before {
                improved = true;
            } else {
                orders[layer_idx].swap(i, i + 1);
            }
        }
    }
}

fn local_layer_crossings(
    orders: &[Vec<usize>],
    layer_idx: usize,
    _v_in: &[Vec<(usize, usize)>],
    v_out: &[Vec<(usize, usize)>],
) -> usize {
    let mut total = 0usize;
    if layer_idx > 0 {
        total += count_bilayer_crossings(&orders[layer_idx - 1], &orders[layer_idx], v_out);
    }
    if layer_idx + 1 < orders.len() {
        total += count_bilayer_crossings(&orders[layer_idx], &orders[layer_idx + 1], v_out);
    }
    total
}

fn count_all_crossings(orders: &[Vec<usize>], v_out: &[Vec<(usize, usize)>]) -> usize {
    let mut total = 0usize;
    for l in 0..orders.len().saturating_sub(1) {
        total += count_bilayer_crossings(&orders[l], &orders[l + 1], v_out);
    }
    total
}

fn count_bilayer_crossings(
    upper: &[usize],
    lower: &[usize],
    v_out: &[Vec<(usize, usize)>],
) -> usize {
    let mut lower_pos: BTreeMap<usize, usize> = BTreeMap::new();
    for (idx, &v) in lower.iter().enumerate() {
        lower_pos.insert(v, idx);
    }
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for (u_idx, &u) in upper.iter().enumerate() {
        for &(v, _) in &v_out[u] {
            if let Some(&v_idx) = lower_pos.get(&v) {
                edges.push((u_idx, v_idx));
            }
        }
    }
    let mut crossings = 0usize;
    for i in 0..edges.len() {
        for j in (i + 1)..edges.len() {
            let (u1, v1) = edges[i];
            let (u2, v2) = edges[j];
            if (u1 < u2 && v1 > v2) || (u1 > u2 && v1 < v2) {
                crossings += 1;
            }
        }
    }
    crossings
}
