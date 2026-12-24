//! P4: Deterministic per-scope layered layout (Eades-Lin-Smyth cycle breaking,
//! longest-path + source-pull layering, dummy nodes, median/barycenter crossing
//! reduction, cross-axis positioning, channel-density layer gaps, 4 flow directions).

mod crossing;
mod cycle_break;
mod place;
mod placement;
mod rank;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use p2a_schema::FlowDirection;

use crate::error::LayoutError;
use crate::geometry::{IntPoint, IntSize};
use crate::hierarchy::{BoundaryFlow, LiftedEdge};
use crate::limits::{CancelGuard, LayoutLimits};
use crate::metrics::LayoutMetrics;
use crate::scene::SceneEdge;

use self::crossing::{build_virtual_layers, reduce_crossings};
use self::cycle_break::{assign_layers, build_oriented_dag};
use self::placement::{place_layered_component, LayeredPlacementInput};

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

pub struct ScopeLayoutRequest<'a> {
    pub children: &'a [String],
    pub child_sizes: &'a BTreeMap<String, IntSize>,
    pub lifted_edges: &'a [LiftedEdge],
    pub boundary_flows: &'a BTreeMap<String, BoundaryFlow>,
    pub scene_edges: &'a BTreeMap<String, SceneEdge>,
    pub direction: FlowDirection,
    pub metrics: &'a LayoutMetrics,
    pub grid: i32,
    pub limits: &'a LayoutLimits,
    pub cancel: &'a CancelGuard<'a>,
}

pub fn layout_scope_components(
    req: &ScopeLayoutRequest<'_>,
) -> Result<ScopeLayoutOutput, LayoutError> {
    if req.children.is_empty() {
        return Ok(ScopeLayoutOutput {
            components: Vec::new(),
            sweeps_run: 0,
        });
    }

    let raw_components = split_connected_components(req.children, req.lifted_edges);
    let mut components = Vec::with_capacity(raw_components.len());
    let mut total_sweeps = 0usize;

    for comp_nodes in raw_components {
        req.cancel.check()?;
        let min_id = comp_nodes.first().cloned().unwrap_or_default();
        if comp_nodes.len() == 1 {
            let only = &comp_nodes[0];
            let sz = req.child_sizes.get(only).copied().unwrap_or(IntSize::ZERO);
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
        let comp_edges: Vec<&LiftedEdge> = req
            .lifted_edges
            .iter()
            .filter(|e| {
                e.from_child != e.to_child
                    && comp_set.contains(e.from_child.as_str())
                    && comp_set.contains(e.to_child.as_str())
            })
            .collect();

        let (placement, sweeps) = layout_connected_component(&comp_nodes, &comp_edges, req)?;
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

fn split_connected_components(
    children: &[String],
    lifted_edges: &[LiftedEdge],
) -> Vec<Vec<String>> {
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
    raw_components
}

fn layout_connected_component(
    nodes: &[String],
    edges: &[&LiftedEdge],
    req: &ScopeLayoutRequest<'_>,
) -> Result<(ComponentPlacement, usize), LayoutError> {
    let dag = build_oriented_dag(nodes, edges, req.boundary_flows);
    let layer = assign_layers(&dag);
    let mut virtual_layers = build_virtual_layers(dag.n, &dag.dag_edge_weights, &layer);
    let (best_orders, sweeps_run) = reduce_crossings(
        &mut virtual_layers,
        req.limits.max_crossing_sweeps,
        req.cancel,
    )?;

    // Extract real-only ordering per layer.
    let real_layers: Vec<Vec<usize>> = best_orders
        .iter()
        .map(|ord| ord.iter().copied().filter(|&v| v < dag.n).collect())
        .collect();

    let placement = place_layered_component(&LayeredPlacementInput {
        nodes,
        child_sizes: req.child_sizes,
        lifted_edges: edges,
        scene_edges: req.scene_edges,
        layer: &layer,
        real_layers: &real_layers,
        gap_edge_counts: &virtual_layers.gap_edge_counts,
        adj: &dag.adj,
        rev_adj: &dag.rev_adj,
        direction: req.direction,
        metrics: req.metrics,
        grid: req.grid,
    });

    Ok((placement, sweeps_run))
}
