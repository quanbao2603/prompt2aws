//! Human-readable topology diff summary & destructive-delete detector for approval previews.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::patch::TopologyOperation;
use p2a_schema::{ArchitecturePage, TopologyPatch};
use serde::{Deserialize, Serialize};

/// Structured semantic diff presented to the user before approval/commit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopologyDiffSummary {
    pub patch_summary: String,
    #[serde(default)]
    pub summary: String,
    pub added_containers: Vec<String>,
    pub updated_containers: Vec<String>,
    pub deleted_containers: Vec<String>,
    pub added_nodes: Vec<String>,
    pub updated_nodes: Vec<String>,
    pub deleted_nodes: Vec<String>,
    pub moved_nodes: Vec<String>,
    pub added_edges: Vec<String>,
    pub updated_edges: Vec<String>,
    pub deleted_edges: Vec<String>,
    pub deleted_containers_with_children: BTreeMap<String, usize>,
    pub deleted_nodes_with_edges: BTreeMap<String, usize>,
    pub has_destructive_deletes: bool,
    pub affected_elements: usize,
    pub bullet_lines: Vec<String>,
}

/// Computes a deterministic semantic diff summary against the current page state.
pub fn summarize_topology_patch(
    page: &ArchitecturePage,
    patch: &TopologyPatch,
) -> TopologyDiffSummary {
    let mut diff = TopologyDiffSummary {
        patch_summary: patch.summary.clone(),
        summary: patch.summary.clone(),
        ..Default::default()
    };

    for op in &patch.operations {
        match op {
            TopologyOperation::AddContainer { container } => {
                diff.added_containers.push(container.id.clone());
                diff.bullet_lines.push(format!(
                    "+ container '{}' ({})",
                    container.id, container.label
                ));
            }
            TopologyOperation::UpdateContainer { id, .. } => {
                diff.updated_containers.push(id.clone());
                diff.bullet_lines.push(format!("~ container '{id}'"));
            }
            TopologyOperation::DeleteContainer { id, cascade } => {
                diff.deleted_containers.push(id.clone());
                let descendants = count_container_descendants(page, id);
                if descendants > 0 {
                    diff.deleted_containers_with_children
                        .insert(id.clone(), descendants);
                    diff.has_destructive_deletes = true;
                }
                diff.bullet_lines.push(format!(
                    "- container '{id}' (cascade={cascade}, descendants={descendants})"
                ));
            }
            TopologyOperation::AddNode { node } => {
                diff.added_nodes.push(node.id.clone());
                diff.bullet_lines
                    .push(format!("+ node '{}' ({})", node.id, node.label));
            }
            TopologyOperation::UpdateNode { id, .. } => {
                diff.updated_nodes.push(id.clone());
                diff.bullet_lines.push(format!("~ node '{id}'"));
            }
            TopologyOperation::DeleteNode { id, cascade } => {
                diff.deleted_nodes.push(id.clone());
                let connected = page
                    .topology
                    .edges
                    .iter()
                    .filter(|e| e.from == *id || e.to == *id)
                    .count();
                if connected > 0 {
                    diff.deleted_nodes_with_edges.insert(id.clone(), connected);
                    diff.has_destructive_deletes = true;
                }
                diff.bullet_lines.push(format!(
                    "- node '{id}' (cascade={cascade}, connected_edges={connected})"
                ));
            }
            TopologyOperation::MoveNodeParent { id, parent } => {
                diff.moved_nodes.push(id.clone());
                diff.bullet_lines.push(format!(
                    "-> move node '{id}' parent={}",
                    parent.as_deref().unwrap_or("<root>")
                ));
            }
            TopologyOperation::AddEdge { edge } => {
                diff.added_edges.push(edge.id.clone());
                diff.bullet_lines.push(format!(
                    "+ edge '{}' ({} -> {})",
                    edge.id, edge.from, edge.to
                ));
            }
            TopologyOperation::UpdateEdge { id, .. } => {
                diff.updated_edges.push(id.clone());
                diff.bullet_lines.push(format!("~ edge '{id}'"));
            }
            TopologyOperation::DeleteEdge { id } => {
                diff.deleted_edges.push(id.clone());
                diff.bullet_lines.push(format!("- edge '{id}'"));
            }
            TopologyOperation::AddAnnotation { annotation } => {
                diff.bullet_lines
                    .push(format!("+ annotation '{}'", annotation.id));
            }
            TopologyOperation::UpdateAnnotation { id, .. } => {
                diff.bullet_lines.push(format!("~ annotation '{id}'"));
            }
            TopologyOperation::DeleteAnnotation { id } => {
                diff.bullet_lines.push(format!("- annotation '{id}'"));
            }
        }
    }

    diff.affected_elements = patch.operations.len();
    diff
}

fn count_container_descendants(page: &ArchitecturePage, root_id: &str) -> usize {
    let mut subtree: BTreeSet<&str> = BTreeSet::new();
    subtree.insert(root_id);
    loop {
        let before = subtree.len();
        for c in &page.topology.containers {
            if let Some(parent) = c.parent.as_deref() {
                if subtree.contains(parent) {
                    subtree.insert(c.id.as_str());
                }
            }
        }
        if subtree.len() == before {
            break;
        }
    }
    let child_containers = subtree.len().saturating_sub(1);
    let child_nodes = page
        .topology
        .nodes
        .iter()
        .filter(|n| n.parent.as_deref().is_some_and(|p| subtree.contains(p)))
        .count();
    child_containers + child_nodes
}
