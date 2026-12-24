use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Container, ContainerKind};
use p2a_schema::{ArchitectureDocument, Severity, ValidationIssue};
use serde::{Deserialize, Serialize};

use crate::healer::vision_sanity::is_isolated_node_exempt;

use super::{AI_VISION_DISCONNECTED_GROUP_CODE, AI_VISION_ISOLATED_NODE_CODE};

/// Summary of an isolated `component_group` detected during Vision connectivity audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisconnectedComponentGroup {
    pub container_id: String,
    pub label: String,
    pub child_node_ids: Vec<String>,
}

/// Pure deterministic Vision connectivity audit helper.
///
/// When a page has `>= 2` containers that hold nodes, returns every `component_group` containing
/// `>= 1` node whose entire subtree (container ID + descendant container IDs + descendant node IDs)
/// has ZERO edges connecting to any node or container outside that subtree.
pub fn find_disconnected_component_groups(
    doc: &ArchitectureDocument,
    page_id: &str,
) -> Vec<DisconnectedComponentGroup> {
    let Some(page) = doc.pages.iter().find(|p| p.id == page_id) else {
        return Vec::new();
    };

    let mut child_containers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut direct_nodes: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for container in &page.topology.containers {
        if let Some(parent_id) = container.parent.as_deref() {
            child_containers
                .entry(parent_id)
                .or_default()
                .push(container.id.as_str());
        }
    }
    for node in &page.topology.nodes {
        if let Some(parent_id) = node.parent.as_deref() {
            direct_nodes
                .entry(parent_id)
                .or_default()
                .push(node.id.as_str());
        }
    }

    let containers_holding_nodes = page
        .topology
        .containers
        .iter()
        .filter(|c| {
            direct_nodes
                .get(c.id.as_str())
                .is_some_and(|nodes| !nodes.is_empty())
        })
        .count();
    if containers_holding_nodes < 2 {
        return Vec::new();
    }

    let mut disconnected = Vec::new();
    for container in &page.topology.containers {
        if container.kind != ContainerKind::ComponentGroup {
            continue;
        }
        let (subtree_ids, mut child_node_ids) =
            collect_container_subtree(container.id.as_str(), &child_containers, &direct_nodes);
        if child_node_ids.is_empty() {
            continue;
        }
        child_node_ids.sort();

        let has_cross_boundary_edge = page.topology.edges.iter().any(|edge| {
            let from_in = subtree_ids.contains(edge.from.as_str());
            let to_in = subtree_ids.contains(edge.to.as_str());
            from_in != to_in
        });
        if !has_cross_boundary_edge {
            disconnected.push(DisconnectedComponentGroup {
                container_id: container.id.clone(),
                label: container.label.clone(),
                child_node_ids,
            });
        }
    }

    disconnected.sort_by(|a, b| a.container_id.cmp(&b.container_id));
    disconnected
}

fn collect_container_subtree<'a>(
    root_id: &'a str,
    child_containers: &BTreeMap<&'a str, Vec<&'a str>>,
    direct_nodes: &BTreeMap<&'a str, Vec<&'a str>>,
) -> (BTreeSet<&'a str>, Vec<String>) {
    let mut subtree_containers: BTreeSet<&'a str> = BTreeSet::new();
    let mut stack: Vec<&'a str> = vec![root_id];
    while let Some(curr) = stack.pop() {
        if subtree_containers.insert(curr) {
            if let Some(children) = child_containers.get(curr) {
                for &child in children {
                    stack.push(child);
                }
            }
        }
    }

    let mut subtree_ids: BTreeSet<&'a str> = subtree_containers.clone();
    let mut child_node_ids = Vec::new();
    for &cid in &subtree_containers {
        if let Some(nodes) = direct_nodes.get(cid) {
            for &nid in nodes {
                subtree_ids.insert(nid);
                child_node_ids.push(nid.to_string());
            }
        }
    }
    (subtree_ids, child_node_ids)
}

/// Pure deterministic Vision audit helper detecting isolated nodes with zero incident edges.
///
/// Returns `(node_id, label, parent_container)` sorted by `node_id` for every node that is not
/// referenced by any edge (`from` or `to`) when `page.topology.nodes.len() >= 4`.
pub fn find_isolated_vision_nodes(
    doc: &ArchitectureDocument,
    page_id: &str,
) -> Vec<(String, String, Option<String>)> {
    let Some(page) = doc.pages.iter().find(|p| p.id == page_id) else {
        return Vec::new();
    };
    if page.topology.nodes.len() < 4 {
        return Vec::new();
    }

    let mut touched_nodes: BTreeSet<&str> = BTreeSet::new();
    for edge in &page.topology.edges {
        touched_nodes.insert(edge.from.as_str());
        touched_nodes.insert(edge.to.as_str());
    }
    let containers_by_id: BTreeMap<&str, &Container> = page
        .topology
        .containers
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();

    let mut isolated: Vec<(String, String, Option<String>)> = page
        .topology
        .nodes
        .iter()
        .filter(|node| {
            !touched_nodes.contains(node.id.as_str())
                && !is_isolated_node_exempt(node, &containers_by_id)
        })
        .map(|node| (node.id.clone(), node.label.clone(), node.parent.clone()))
        .collect();
    isolated.sort_by(|a, b| a.0.cmp(&b.0));
    isolated
}

pub(crate) fn collect_vision_audit_issues(
    disconnected: &[DisconnectedComponentGroup],
    isolated: &[(String, String, Option<String>)],
    edge_anomalies: &[ValidationIssue],
    severity: Severity,
) -> Vec<ValidationIssue> {
    let mut out = Vec::with_capacity(disconnected.len() + isolated.len() + edge_anomalies.len());
    out.extend(build_disconnected_group_issues(disconnected, severity));
    out.extend(build_isolated_node_issues(isolated, severity));
    out.extend(edge_anomalies.iter().cloned().map(|mut issue| {
        issue.severity = severity;
        issue
    }));
    out
}

fn build_disconnected_group_issues(
    disconnected: &[DisconnectedComponentGroup],
    severity: Severity,
) -> Vec<ValidationIssue> {
    disconnected
        .iter()
        .map(|g| ValidationIssue {
            code: AI_VISION_DISCONNECTED_GROUP_CODE.to_string(),
            severity,
            path: format!("topology.containers.{}", g.container_id),
            message: format!(
                "component_group '{}' (label: '{}', child nodes: [{}]) has zero edges connecting to any node or container outside this group; re-check the attached image for missed cross-group arrows, branched T-junctions, or container-border connectors",
                g.container_id,
                g.label,
                g.child_node_ids.join(", ")
            ),
        })
        .collect()
}

fn build_isolated_node_issues(
    isolated: &[(String, String, Option<String>)],
    severity: Severity,
) -> Vec<ValidationIssue> {
    isolated
        .iter()
        .map(|(node_id, label, parent)| {
            let parent_desc = parent
                .as_deref()
                .map(|p| format!(", parent: '{p}'"))
                .unwrap_or_default();
            ValidationIssue {
                code: AI_VISION_ISOLATED_NODE_CODE.to_string(),
                severity,
                path: format!("topology.nodes.{node_id}"),
                message: format!(
                    "node '{node_id}' (label: '{label}'{parent_desc}) has zero incident edges; re-check the attached diagram image for missed incoming or outgoing arrows connected to this node"
                ),
            }
        })
        .collect()
}
