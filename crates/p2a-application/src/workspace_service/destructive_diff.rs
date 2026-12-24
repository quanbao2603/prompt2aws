//! Semantic destructive diff calculation and DTOs for whole-document replacement (`F-R17-01`).

use std::collections::{BTreeMap, BTreeSet};

use p2a_ports::{ApprovalToken, ProposedAction};
use p2a_schema::{ArchitectureDocument, ArchitecturePage, Topology};
use serde::{Deserialize, Serialize};

/// Counts all direct and transitive child containers and nodes nested under `root_container_id`.
pub(crate) fn count_container_descendants(topology: &Topology, root_container_id: &str) -> usize {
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

/// Canonical `proposal_id` bound into `ApprovalToken`s for destructive whole-document saves/replacements.
pub fn replace_document_proposal_id(document_id: &str, expected_revision: u64) -> String {
    format!("replace_doc:{document_id}:r{expected_revision}")
}

/// Semantic destructive & additive diff summary between an existing document and a proposed document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestructiveDiffSummary {
    pub is_destructive: bool,
    pub removed_pages: usize,
    pub removed_non_empty_pages: usize,
    pub removed_containers: usize,
    pub removed_containers_with_descendants: usize,
    pub removed_nodes: usize,
    pub removed_nodes_with_edges: usize,
    pub removed_edges: usize,
    pub added_pages: usize,
    pub added_containers: usize,
    pub added_nodes: usize,
    pub added_edges: usize,
}

/// Non-mutating preview for whole-document replacement (`POST /api/v1/documents/replace-preview`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplaceDocumentPreview {
    pub document_id: String,
    pub expected_revision: Option<u64>,
    pub existing_revision: Option<u64>,
    pub current_topology_fingerprint: Option<String>,
    pub proposed_topology_fingerprint: String,
    pub diff: DestructiveDiffSummary,
    pub validation: p2a_schema::ValidationReport,
    pub requires_approval: bool,
    pub approval_denied_reason: Option<String>,
    pub proposal_id: Option<String>,
    pub approval_token: Option<ApprovalToken>,
}

/// Evaluates semantic destructive changes between `existing` and `proposed` canonical documents.
pub(crate) fn compute_destructive_diff(
    existing: &ArchitectureDocument,
    proposed: &ArchitectureDocument,
) -> (DestructiveDiffSummary, Vec<ProposedAction>) {
    let existing_pages: BTreeMap<&str, &ArchitecturePage> =
        existing.pages.iter().map(|p| (p.id.as_str(), p)).collect();
    let proposed_pages: BTreeMap<&str, &ArchitecturePage> =
        proposed.pages.iter().map(|p| (p.id.as_str(), p)).collect();

    let mut summary = DestructiveDiffSummary::default();
    let mut actions = Vec::new();

    for old_page in &existing.pages {
        let Some(new_page) = proposed_pages.get(old_page.id.as_str()) else {
            summary.removed_pages = summary.removed_pages.saturating_add(1);
            let elem_count = page_element_count(old_page);
            if elem_count > 0 {
                summary.removed_non_empty_pages = summary.removed_non_empty_pages.saturating_add(1);
                actions.push(ProposedAction::DeleteContainerWithChildren {
                    container_id: old_page.id.clone(),
                    descendant_count: elem_count,
                });
            }
            summary.removed_containers = summary
                .removed_containers
                .saturating_add(old_page.topology.containers.len());
            summary.removed_nodes = summary
                .removed_nodes
                .saturating_add(old_page.topology.nodes.len());
            summary.removed_edges = summary
                .removed_edges
                .saturating_add(old_page.topology.edges.len());
            continue;
        };
        diff_page_destructive(old_page, new_page, &mut summary, &mut actions);
    }

    for new_page in &proposed.pages {
        if !existing_pages.contains_key(new_page.id.as_str()) {
            summary.added_pages = summary.added_pages.saturating_add(1);
            summary.added_containers = summary
                .added_containers
                .saturating_add(new_page.topology.containers.len());
            summary.added_nodes = summary
                .added_nodes
                .saturating_add(new_page.topology.nodes.len());
            summary.added_edges = summary
                .added_edges
                .saturating_add(new_page.topology.edges.len());
        }
    }

    summary.is_destructive =
        summary.removed_pages > 0 || summary.removed_containers > 0 || summary.removed_nodes > 0;
    if summary.is_destructive {
        actions.push(ProposedAction::ImportOverwrite {
            target_id: existing.meta.id.clone(),
        });
    }
    (summary, actions)
}

fn diff_page_destructive(
    old_page: &ArchitecturePage,
    new_page: &ArchitecturePage,
    summary: &mut DestructiveDiffSummary,
    actions: &mut Vec<ProposedAction>,
) {
    let old_c: BTreeSet<&str> = old_page
        .topology
        .containers
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    let new_c: BTreeSet<&str> = new_page
        .topology
        .containers
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    for c in &old_page.topology.containers {
        if !new_c.contains(c.id.as_str()) {
            summary.removed_containers = summary.removed_containers.saturating_add(1);
            let desc = count_container_descendants(&old_page.topology, &c.id);
            if desc > 0 {
                summary.removed_containers_with_descendants = summary
                    .removed_containers_with_descendants
                    .saturating_add(1);
                actions.push(ProposedAction::DeleteContainerWithChildren {
                    container_id: c.id.clone(),
                    descendant_count: desc,
                });
            }
        }
    }
    for c in &new_page.topology.containers {
        if !old_c.contains(c.id.as_str()) {
            summary.added_containers = summary.added_containers.saturating_add(1);
        }
    }

    let old_n: BTreeSet<&str> = old_page
        .topology
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    let new_n: BTreeSet<&str> = new_page
        .topology
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    for n in &old_page.topology.nodes {
        if !new_n.contains(n.id.as_str()) {
            summary.removed_nodes = summary.removed_nodes.saturating_add(1);
            let edge_count = count_node_edges(&old_page.topology, &n.id);
            if edge_count > 0 {
                summary.removed_nodes_with_edges =
                    summary.removed_nodes_with_edges.saturating_add(1);
                actions.push(ProposedAction::DeleteNodeWithEdges {
                    node_id: n.id.clone(),
                    edge_count,
                });
            }
        }
    }
    for n in &new_page.topology.nodes {
        if !old_n.contains(n.id.as_str()) {
            summary.added_nodes = summary.added_nodes.saturating_add(1);
        }
    }

    let old_e: BTreeSet<&str> = old_page
        .topology
        .edges
        .iter()
        .map(|e| e.id.as_str())
        .collect();
    let new_e: BTreeSet<&str> = new_page
        .topology
        .edges
        .iter()
        .map(|e| e.id.as_str())
        .collect();
    summary.removed_edges = summary
        .removed_edges
        .saturating_add(old_e.difference(&new_e).count());
    summary.added_edges = summary
        .added_edges
        .saturating_add(new_e.difference(&old_e).count());
}

fn page_element_count(page: &ArchitecturePage) -> usize {
    page.topology
        .containers
        .len()
        .saturating_add(page.topology.nodes.len())
        .saturating_add(page.topology.edges.len())
}

fn count_node_edges(topology: &Topology, node_id: &str) -> usize {
    topology
        .edges
        .iter()
        .filter(|e| e.from == node_id || e.to == node_id)
        .count()
}

pub(crate) fn new_doc_diff_summary(doc: &ArchitectureDocument) -> DestructiveDiffSummary {
    let mut summary = DestructiveDiffSummary {
        added_pages: doc.pages.len(),
        ..Default::default()
    };
    for p in &doc.pages {
        summary.added_containers = summary
            .added_containers
            .saturating_add(p.topology.containers.len());
        summary.added_nodes = summary.added_nodes.saturating_add(p.topology.nodes.len());
        summary.added_edges = summary.added_edges.saturating_add(p.topology.edges.len());
    }
    summary
}
