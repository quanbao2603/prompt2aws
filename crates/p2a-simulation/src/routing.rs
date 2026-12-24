//! Relation-aware graph construction and traffic/control-flow classification (`CORE-P2-3`).

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_schema::model::{ArchitecturePage, EdgeRelation, NodeSimProfile};
use p2a_schema::{ArchitectureDocument, NodeKind};

use crate::profiles::{merge_node_profile, SimulationProfileRegistry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EdgeFlowClass {
    DataFlow,
    ControlFlow,
    Observability,
    IamAccess,
}

impl EdgeFlowClass {
    pub(crate) const fn is_primary_traffic(self) -> bool {
        matches!(self, Self::DataFlow)
    }
}

pub(crate) fn classify_edge_relation(relation: Option<EdgeRelation>) -> EdgeFlowClass {
    match relation {
        None
        | Some(
            EdgeRelation::Traffic
            | EdgeRelation::DataRead
            | EdgeRelation::DataWrite
            | EdgeRelation::EventTrigger,
        ) => EdgeFlowClass::DataFlow,
        Some(EdgeRelation::Deploy) => EdgeFlowClass::ControlFlow,
        Some(EdgeRelation::Monitoring) => EdgeFlowClass::Observability,
        Some(EdgeRelation::Auth) => EdgeFlowClass::IamAccess,
    }
}

pub(crate) struct SimulationGraph {
    pub(crate) outgoing: BTreeMap<String, Vec<String>>,
    pub(crate) node_profiles: BTreeMap<String, NodeSimProfile>,
    pub(crate) entry_nodes: Vec<String>,
    pub(crate) control_edges_skipped: u64,
}

pub(crate) fn build_simulation_graph(
    canonical: &ArchitectureDocument,
    page: &ArchitecturePage,
    include_control_flow: bool,
    profiles: &SimulationProfileRegistry,
    catalog: Option<&CatalogRegistry>,
    config_overrides: &BTreeMap<String, NodeSimProfile>,
) -> SimulationGraph {
    let mut outgoing: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut data_in_degree: BTreeMap<String, usize> = BTreeMap::new();
    let mut data_degree_nodes: BTreeSet<String> = BTreeSet::new();
    let mut node_profiles = BTreeMap::new();
    let doc_overrides = canonical
        .profiles
        .simulation
        .as_ref()
        .map(|s| &s.node_profiles);

    for node in &page.topology.nodes {
        data_in_degree.insert(node.id.clone(), 0);
        let default_prof = profiles.profile_for_node(node, catalog);
        let doc_ov = doc_overrides.and_then(|m| m.get(&node.id));
        let mut merged = merge_node_profile(default_prof, node.simulation.as_ref(), doc_ov);
        if let Some(cfg_ov) = config_overrides.get(&node.id) {
            merged = merge_node_profile(merged, None, Some(cfg_ov));
        }
        node_profiles.insert(node.id.clone(), merged);
    }

    let mut control_edges_skipped = 0u64;
    for edge in &page.topology.edges {
        if !data_in_degree.contains_key(&edge.from) || !data_in_degree.contains_key(&edge.to) {
            continue;
        }
        let flow_class = classify_edge_relation(edge.relation);
        if !include_control_flow && !flow_class.is_primary_traffic() {
            control_edges_skipped += 1;
            continue;
        }
        data_degree_nodes.insert(edge.from.clone());
        data_degree_nodes.insert(edge.to.clone());
        outgoing
            .entry(edge.from.clone())
            .or_default()
            .push(edge.to.clone());
        if let Some(deg) = data_in_degree.get_mut(&edge.to) {
            *deg += 1;
        }
    }

    let mut entry_nodes: Vec<String> = page
        .topology
        .nodes
        .iter()
        .filter(|n| {
            matches!(n.kind, NodeKind::Actor | NodeKind::TrafficSource)
                || (data_in_degree.get(&n.id).copied().unwrap_or(0) == 0
                    && (data_degree_nodes.is_empty() || data_degree_nodes.contains(&n.id)))
        })
        .map(|n| n.id.clone())
        .collect();
    if entry_nodes.is_empty() {
        entry_nodes = page
            .topology
            .nodes
            .iter()
            .filter(|n| data_in_degree.get(&n.id).copied().unwrap_or(0) == 0)
            .map(|n| n.id.clone())
            .collect();
    }
    if entry_nodes.is_empty() {
        if let Some(first) = page.topology.nodes.first() {
            entry_nodes.push(first.id.clone());
        }
    }

    SimulationGraph {
        outgoing,
        node_profiles,
        entry_nodes,
        control_edges_skipped,
    }
}
