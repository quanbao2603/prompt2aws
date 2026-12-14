use std::collections::BTreeSet;

use p2a_ports::ProposedAction;
use p2a_schema::{
    ArchitectureDocument, ArchitecturePage, Topology, TopologyOperation, TopologyPatch,
};

use crate::ApplicationError;

/// Inspects `patch.operations` against `page.topology` and returns all destructive delete
/// actions requiring `PolicyPort` evaluation (`DeleteContainerWithChildren`, `DeleteNodeWithEdges`).
pub(super) fn collect_destructive_delete_actions(
    page: &ArchitecturePage,
    patch: &TopologyPatch,
) -> Vec<ProposedAction> {
    let mut actions = Vec::new();
    for op in &patch.operations {
        match op {
            TopologyOperation::DeleteContainer { id, .. } => {
                let descendant_count = count_container_descendants(&page.topology, id);
                if descendant_count > 0 {
                    actions.push(ProposedAction::DeleteContainerWithChildren {
                        container_id: id.clone(),
                        descendant_count,
                    });
                }
            }
            TopologyOperation::DeleteNode { id, .. } => {
                let edge_count = page
                    .topology
                    .edges
                    .iter()
                    .filter(|e| e.from == *id || e.to == *id)
                    .count();
                if edge_count > 0 {
                    actions.push(ProposedAction::DeleteNodeWithEdges {
                        node_id: id.clone(),
                        edge_count,
                    });
                }
            }
            _ => {}
        }
    }
    actions
}

/// Counts all direct and transitive child containers and nodes nested under `root_container_id`.
pub(in crate::workspace_service) fn count_container_descendants(
    topology: &Topology,
    root_container_id: &str,
) -> usize {
    let mut visited_containers: BTreeSet<&str> = BTreeSet::new();
    let mut queue: Vec<&str> = vec![root_container_id];
    visited_containers.insert(root_container_id);

    let mut descendant_containers = 0usize;
    let mut descendant_nodes = 0usize;

    while let Some(current_id) = queue.pop() {
        for container in &topology.containers {
            if container.parent.as_deref() == Some(current_id)
                && visited_containers.insert(container.id.as_str())
            {
                descendant_containers = descendant_containers.saturating_add(1);
                queue.push(container.id.as_str());
            }
        }
        for node in &topology.nodes {
            if node.parent.as_deref() == Some(current_id) {
                descendant_nodes = descendant_nodes.saturating_add(1);
            }
        }
    }

    descendant_containers.saturating_add(descendant_nodes)
}

fn norm_edge_label(label: Option<&str>) -> &str {
    label.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("")
}

pub(super) fn enforce_no_duplicate_edge_on_update(
    doc: &ArchitectureDocument,
    patch: &TopologyPatch,
) -> Result<(), ApplicationError> {
    let Some(page) = doc.pages.iter().find(|p| p.id == patch.target_page_id) else {
        return Ok(());
    };
    for op in &patch.operations {
        let TopologyOperation::UpdateEdge { id, changes } = op else {
            continue;
        };
        let Some(target) = (changes.from.is_some() || changes.to.is_some())
            .then(|| page.topology.edges.iter().find(|e| e.id == *id))
            .flatten()
        else {
            continue;
        };
        let next_from = changes.from.as_deref().unwrap_or(target.from.as_str());
        let next_to = changes.to.as_deref().unwrap_or(target.to.as_str());
        if next_from == target.from && next_to == target.to {
            continue;
        }
        let next_rel = changes.relation.unwrap_or(target.relation);
        let next_lbl = norm_edge_label(
            changes
                .label
                .as_ref()
                .map_or(target.label.as_deref(), |o| o.as_deref()),
        );
        let dup = page.topology.edges.iter().any(|other| {
            other.id != *id
                && other.from == next_from
                && other.to == next_to
                && other.relation == next_rel
                && norm_edge_label(other.label.as_deref()) == next_lbl
        });
        if dup {
            return Err(ApplicationError::Conflict {
                code: "APP_DUPLICATE_EDGE",
                message: format!(
                    "edge ({next_from} -> {next_to}) with the same relation and label already exists on page '{}'",
                    page.id
                ),
            });
        }
    }
    Ok(())
}
