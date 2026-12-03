//! P4: Deterministic per-scope layered layout (Eades-Lin-Smyth cycle breaking,
//! longest-path + source-pull layering, dummy nodes, median/barycenter crossing
//! reduction, cross-axis positioning, channel-density layer gaps, 4 flow directions).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use p2a_schema::FlowDirection;

use crate::error::LayoutError;
use crate::geometry::{snap_to_grid, snap_up_to_grid, IntPoint, IntSize};
use crate::hierarchy::LiftedEdge;
use crate::limits::{CancelGuard, LayoutLimits};
use crate::metrics::LayoutMetrics;

#[derive(Debug, Clone)]
pub struct ComponentPlacement {
    pub min_id: String,
    pub is_isolated: bool,
    pub size: IntSize,
    pub positions: BTreeMap<String, IntPoint>,
}

#[derive(Debug, Clone)]
pub struct ScopeLayoutOutput {
    pub components: Vec<ComponentPlacement>,
    pub sweeps_run: usize,
}

#[allow(clippy::too_many_arguments)]
pub fn layout_scope_components(
    children: &[String],
    child_sizes: &BTreeMap<String, IntSize>,
    lifted_edges: &[LiftedEdge],
    direction: FlowDirection,
    metrics: &LayoutMetrics,
    grid: i32,
    limits: &LayoutLimits,
    cancel: &CancelGuard<'_>,
) -> Result<ScopeLayoutOutput, LayoutError> {
    if children.is_empty() {
        return Ok(ScopeLayoutOutput {
            components: Vec::new(),
            sweeps_run: 0,
        });
    }

    // Build undirected adjacency for connected-component splitting.
    let child_set: BTreeSet<&str> = children.iter().map(|s| s.as_str()).collect();
    let mut undirected: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for id in children {
        undirected.insert(id.as_str(), BTreeSet::new());
    }
    for edge in lifted_edges {
        if edge.from_child != edge.to_child
            && child_set.contains(edge.from_child.as_str())
            && child_set.contains(edge.to_child.as_str())
        {
            if let Some(s) = undirected.get_mut(edge.from_child.as_str()) {
                s.insert(edge.to_child.as_str());
            }
            if let Some(s) = undirected.get_mut(edge.to_child.as_str()) {
                s.insert(edge.from_child.as_str());
            }
        }
    }

    let mut visited: BTreeSet<&str> = BTreeSet::new();
    let mut raw_components: Vec<Vec<String>> = Vec::new();
    for id in children {
        if visited.contains(id.as_str()) {
            continue;
        }
        let mut comp = Vec::new();
        let mut queue = VecDeque::new();
        visited.insert(id.as_str());
        queue.push_back(id.as_str());
        while let Some(u) = queue.pop_front() {
            comp.push(u.to_string());
            if let Some(neighbors) = undirected.get(u) {
                for &v in neighbors {
                    if visited.insert(v) {
                        queue.push_back(v);
                    }
                }
            }
        }
        comp.sort();
        raw_components.push(comp);
    }

    let mut components = Vec::with_capacity(raw_components.len());
    let mut total_sweeps = 0usize;

    for comp_nodes in raw_components {
        cancel.check()?;
        let min_id = comp_nodes.first().cloned().unwrap_or_default();
        if comp_nodes.len() == 1 {
            let only = &comp_nodes[0];
            let sz = child_sizes.get(only).copied().unwrap_or(IntSize::ZERO);
            let mut positions = BTreeMap::new();
            positions.insert(only.clone(), IntPoint::ZERO);
            components.push(ComponentPlacement {
                min_id,
                is_isolated: true,
                size: sz,
                positions,
            });
            continue;
        }

        let comp_set: BTreeSet<&str> = comp_nodes.iter().map(|s| s.as_str()).collect();
        let comp_edges: Vec<&LiftedEdge> = lifted_edges
            .iter()
            .filter(|e| {
                e.from_child != e.to_child
                    && comp_set.contains(e.from_child.as_str())
                    && comp_set.contains(e.to_child.as_str())
            })
            .collect();

        let (placement, sweeps) = layout_connected_component(
            &comp_nodes,
            child_sizes,
            &comp_edges,
            direction,
            metrics,
            grid,
            limits,
            cancel,
        )?;
        total_sweeps = total_sweeps.saturating_add(sweeps);
        components.push(placement);
    }

    // Sort: non-isolated first (by min_id), then isolated singletons (by min_id).
    components.sort_by(|a, b| {
        a.is_isolated
            .cmp(&b.is_isolated)
            .then_with(|| a.min_id.cmp(&b.min_id))
    });

    Ok(ScopeLayoutOutput {
        components,
        sweeps_run: total_sweeps,
    })
}

#[allow(clippy::too_many_arguments)]
fn layout_connected_component(
    nodes: &[String],
    child_sizes: &BTreeMap<String, IntSize>,
    edges: &[&LiftedEdge],
    direction: FlowDirection,
    metrics: &LayoutMetrics,
    grid: i32,
    limits: &LayoutLimits,
    cancel: &CancelGuard<'_>,
) -> Result<(ComponentPlacement, usize), LayoutError> {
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

    // 4.3 Layer assignment: longest path from sources + pull source-only nodes closer to targets.
    let mut layer = vec![0usize; n];
    let mut queue: VecDeque<usize> = VecDeque::new();
    let mut rem_in = in_deg.clone();
    for (u, &deg) in rem_in.iter().enumerate() {
        if deg == 0 {
            queue.push_back(u);
        }
    }
    while let Some(u) = queue.pop_front() {
        for &(v, _) in &adj[u] {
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
        if in_deg[u] == 0 && !adj[u].is_empty() {
            if let Some(min_target_layer) = adj[u].iter().map(|&(v, _)| layer[v]).min() {
                if min_target_layer > 0 {
                    layer[u] = min_target_layer - 1;
                }
            }
        }
    }

    let num_layers = layer.iter().copied().max().unwrap_or(0) + 1;

    // 4.4 Insert dummy nodes for multi-layer edges (crossing reduction only).
    #[derive(Debug, Clone)]
    enum LayerNode {
        Real(usize),
        Dummy(usize),
    }

    let mut layer_nodes: Vec<Vec<LayerNode>> = vec![Vec::new(); num_layers];
    for (u, &l) in layer.iter().enumerate() {
        layer_nodes[l].push(LayerNode::Real(u));
    }

    let mut total_virtual = n;
    // Map virtual index -> layer
    let mut v_layer: Vec<usize> = layer.clone();
    let mut v_out: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    let mut v_in: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    let mut gap_edge_counts: Vec<usize> = vec![0usize; num_layers.saturating_sub(1)];

    for (&(u, v), &w) in &dag_edge_weights {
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
            for (l, layer_slot) in layer_nodes.iter_mut().enumerate().take(lv).skip(lu + 1) {
                let dummy_idx = total_virtual;
                total_virtual += 1;
                v_layer.push(l);
                v_out.push(Vec::new());
                v_in.push(Vec::new());
                layer_slot.push(LayerNode::Dummy(dummy_idx));
                v_out[prev].push((dummy_idx, w));
                v_in[dummy_idx].push((prev, w));
                prev = dummy_idx;
            }
            v_out[prev].push((v, w));
            v_in[v].push((prev, w));
        }
    }

    let mut orders: Vec<Vec<usize>> = layer_nodes
        .iter()
        .map(|ln| {
            ln.iter()
                .map(|x| match *x {
                    LayerNode::Real(i) | LayerNode::Dummy(i) => i,
                })
                .collect()
        })
        .collect();

    // 4.5 Crossing reduction: alternating sweeps + adjacent transpose.
    let mut best_orders = orders.clone();
    let mut best_crossings = count_all_crossings(&orders, &v_out);
    let mut sweeps_run = 0usize;

    for sweep in 0..limits.max_crossing_sweeps {
        cancel.check()?;
        sweeps_run += 1;
        if best_crossings == 0 {
            break;
        }
        if sweep % 2 == 0 {
            for l in 1..num_layers {
                reorder_layer_by_neighbors(&mut orders, l, l - 1, &v_in);
                transpose_layer(&mut orders, l, &v_in, &v_out);
            }
        } else {
            for l in (0..num_layers.saturating_sub(1)).rev() {
                reorder_layer_by_neighbors(&mut orders, l, l + 1, &v_out);
                transpose_layer(&mut orders, l, &v_in, &v_out);
            }
        }
        let crossings = count_all_crossings(&orders, &v_out);
        if crossings < best_crossings {
            best_crossings = crossings;
            best_orders = orders.clone();
        }
    }

    // Extract real-only ordering per layer.
    let real_layers: Vec<Vec<usize>> = best_orders
        .iter()
        .map(|ord| ord.iter().copied().filter(|&v| v < n).collect())
        .collect();

    // 4.6 & 4.7 Coordinates in canonical (layer_axis, cross_axis) space.
    let is_vertical_flow = matches!(direction, FlowDirection::Tb | FlowDirection::Bt);
    let layer_extent = |u: usize| -> i32 {
        let sz = child_sizes.get(&nodes[u]).copied().unwrap_or(IntSize::ZERO);
        if is_vertical_flow {
            sz.h
        } else {
            sz.w
        }
    };
    let cross_extent = |u: usize| -> i32 {
        let sz = child_sizes.get(&nodes[u]).copied().unwrap_or(IntSize::ZERO);
        if is_vertical_flow {
            sz.w
        } else {
            sz.h
        }
    };

    // Compute X (layer-axis) start of each layer with channel-density gap expansion.
    let mut layer_starts: Vec<i32> = vec![0; num_layers];
    let mut layer_max_extents: Vec<i32> = vec![0; num_layers];
    for (l, members) in real_layers.iter().enumerate() {
        let max_ext = members.iter().map(|&u| layer_extent(u)).max().unwrap_or(0);
        layer_max_extents[l] = max_ext;
        if l + 1 < num_layers {
            let density = gap_edge_counts.get(l).copied().unwrap_or(0);
            let extra = i32::try_from(density)
                .unwrap_or(16)
                .saturating_mul(metrics.track_spacing);
            let gap = snap_up_to_grid(
                metrics
                    .layer_gap_base
                    .saturating_add(extra)
                    .min(metrics.layer_gap_max),
                grid,
            );
            layer_starts[l + 1] = snap_up_to_grid(
                layer_starts[l].saturating_add(max_ext).saturating_add(gap),
                grid,
            );
        }
    }

    // Compute Y (cross-axis) coordinates: pack each layer cleanly then median-align across layers.
    let mut cross_pos = vec![0i32; n];
    for members in &real_layers {
        let mut cursor = 0i32;
        for &u in members {
            cross_pos[u] = cursor;
            cursor = snap_up_to_grid(
                cursor
                    .saturating_add(cross_extent(u))
                    .saturating_add(metrics.node_spacing),
                grid,
            );
        }
    }

    // Two gentle median alignment passes (forward + backward) enforcing strict non-overlap.
    for _pass in 0..2 {
        for layer_members in real_layers.iter().take(num_layers).skip(1) {
            align_layer_cross_coords(
                layer_members,
                &rev_adj,
                &cross_extent,
                metrics.node_spacing,
                grid,
                &mut cross_pos,
            );
        }
        for l in (0..num_layers.saturating_sub(1)).rev() {
            align_layer_cross_coords(
                &real_layers[l],
                &adj,
                &cross_extent,
                metrics.node_spacing,
                grid,
                &mut cross_pos,
            );
        }
    }

    // Normalize cross_pos minimum to 0.
    let min_cross = cross_pos.iter().copied().min().unwrap_or(0);
    for c in &mut cross_pos {
        *c = c.saturating_sub(min_cross);
    }

    // Center each node along its layer's thickness for visual balance.
    let mut layer_pos = vec![0i32; n];
    for (l, members) in real_layers.iter().enumerate() {
        for &u in members {
            let slack = layer_max_extents[l].saturating_sub(layer_extent(u));
            let centered = layer_starts[l].saturating_add(slack / 2);
            layer_pos[u] = snap_to_grid(centered, grid).max(layer_starts[l]);
        }
    }

    let total_layer_span = real_layers
        .iter()
        .enumerate()
        .map(|(l, _)| layer_starts[l].saturating_add(layer_max_extents[l]))
        .max()
        .unwrap_or(0);
    let total_cross_span = (0..n)
        .map(|u| cross_pos[u].saturating_add(cross_extent(u)))
        .max()
        .unwrap_or(0);

    // 4.8 Map canonical (layer_axis, cross_axis) -> (x, y) according to FlowDirection.
    let mut positions: BTreeMap<String, IntPoint> = BTreeMap::new();
    for u in 0..n {
        let sz = child_sizes.get(&nodes[u]).copied().unwrap_or(IntSize::ZERO);
        let lp = layer_pos[u];
        let cp = cross_pos[u];
        let pt = match direction {
            FlowDirection::Lr => IntPoint::new(lp, cp),
            FlowDirection::Tb => IntPoint::new(cp, lp),
            FlowDirection::Rl => IntPoint::new(
                snap_to_grid(
                    total_layer_span.saturating_sub(lp.saturating_add(sz.w)),
                    grid,
                )
                .max(0),
                cp,
            ),
            FlowDirection::Bt => IntPoint::new(
                cp,
                snap_to_grid(
                    total_layer_span.saturating_sub(lp.saturating_add(sz.h)),
                    grid,
                )
                .max(0),
            ),
        };
        positions.insert(nodes[u].clone(), pt);
    }

    let (comp_w, comp_h) = if is_vertical_flow {
        (total_cross_span, total_layer_span)
    } else {
        (total_layer_span, total_cross_span)
    };

    Ok((
        ComponentPlacement {
            min_id: nodes.first().cloned().unwrap_or_default(),
            is_isolated: false,
            size: IntSize::new(comp_w, comp_h),
            positions,
        },
        sweeps_run,
    ))
}

fn align_layer_cross_coords<F>(
    members: &[usize],
    neighbor_adj: &[Vec<(usize, usize)>],
    cross_extent: &F,
    spacing: i32,
    grid: i32,
    cross_pos: &mut [i32],
) where
    F: Fn(usize) -> i32,
{
    if members.is_empty() {
        return;
    }
    let mut desired: Vec<i32> = Vec::with_capacity(members.len());
    for &u in members {
        let mut centers: Vec<i32> = neighbor_adj[u]
            .iter()
            .map(|&(nb, _)| cross_pos[nb].saturating_add(cross_extent(nb) / 2))
            .collect();
        if centers.is_empty() {
            desired.push(cross_pos[u]);
        } else {
            centers.sort_unstable();
            let mid = centers[centers.len() / 2];
            let target = snap_to_grid(mid.saturating_sub(cross_extent(u) / 2), grid);
            desired.push(target);
        }
    }

    // Forward pass enforcing strict non-overlap.
    let mut prev_end: Option<i32> = None;
    for (idx, &u) in members.iter().enumerate() {
        let mut pos = desired[idx];
        if let Some(pe) = prev_end {
            let min_pos = snap_up_to_grid(pe.saturating_add(spacing), grid);
            if pos < min_pos {
                pos = min_pos;
            }
        }
        cross_pos[u] = pos;
        prev_end = Some(pos.saturating_add(cross_extent(u)));
    }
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
    if len < 2 {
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
