//! Non-destructive merge of discovered AWS resources into an existing canonical document.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::ArchitecturePage;
use p2a_schema::{canonicalize_document, ArchitectureDocument};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryMergeSummary {
    pub matched_existing_nodes: Vec<String>,
    pub added_nodes: Vec<String>,
    pub stale_candidates: Vec<String>,
    pub preserved_pinned_overrides: usize,
}

/// Non-destructively merges a newly discovered document into an existing document:
/// - Matches existing nodes by `aws_ref.arn` or `aws_ref.resource_id` and preserves their stable IDs
///   and ALL user-pinned `layout_overrides`.
/// - NEVER auto-deletes existing nodes absent from the latest scan; records them in `stale_candidates`.
pub fn merge_discovered_into_existing(
    existing: &ArchitectureDocument,
    discovered: &ArchitectureDocument,
) -> (ArchitectureDocument, DiscoveryMergeSummary) {
    let mut merged = existing.clone();
    let mut summary = DiscoveryMergeSummary::default();

    let (Some(ex_page), Some(disc_page)) = (merged.pages.first_mut(), discovered.pages.first())
    else {
        return (merged, summary);
    };

    let by_key = index_existing_aws_nodes(ex_page);
    merge_containers(ex_page, disc_page);
    let (seen_existing_indices, id_remap) = merge_nodes(ex_page, disc_page, &by_key, &mut summary);
    merge_edges(ex_page, disc_page, &id_remap);

    // Record stale candidates (existing AWS-bound nodes not observed in this scan) — NEVER delete!
    for (idx, n) in ex_page.topology.nodes.iter().enumerate() {
        if n.aws_ref.is_some() && !seen_existing_indices.contains(&idx) {
            summary.stale_candidates.push(n.id.clone());
        }
    }

    summary.preserved_pinned_overrides = count_pinned_overrides(ex_page);
    (canonicalize_document(&merged), summary)
}

fn index_existing_aws_nodes(page: &ArchitecturePage) -> BTreeMap<String, usize> {
    let mut by_key: BTreeMap<String, usize> = BTreeMap::new();
    for (idx, n) in page.topology.nodes.iter().enumerate() {
        if let Some(ref aref) = n.aws_ref {
            if let Some(arn) = &aref.arn {
                by_key.insert(format!("arn:{arn}"), idx);
            }
            if let Some(rid) = &aref.resource_id {
                by_key.insert(format!("rid:{rid}"), idx);
            }
        }
    }
    by_key
}

fn merge_containers(ex_page: &mut ArchitecturePage, disc_page: &ArchitecturePage) {
    let existing_cids: BTreeSet<String> = ex_page
        .topology
        .containers
        .iter()
        .map(|c| c.id.clone())
        .collect();
    for c in &disc_page.topology.containers {
        if !existing_cids.contains(&c.id) {
            ex_page.topology.containers.push(c.clone());
        }
    }
}

fn merge_nodes(
    ex_page: &mut ArchitecturePage,
    disc_page: &ArchitecturePage,
    by_key: &BTreeMap<String, usize>,
    summary: &mut DiscoveryMergeSummary,
) -> (BTreeSet<usize>, BTreeMap<String, String>) {
    let mut seen_existing_indices: BTreeSet<usize> = BTreeSet::new();
    let mut id_remap: BTreeMap<String, String> = BTreeMap::new();
    let existing_nids: BTreeSet<String> = ex_page
        .topology
        .nodes
        .iter()
        .map(|n| n.id.clone())
        .collect();

    for dn in &disc_page.topology.nodes {
        let matched_idx = dn.aws_ref.as_ref().and_then(|aref| {
            aref.arn
                .as_ref()
                .and_then(|a| by_key.get(&format!("arn:{a}")).copied())
                .or_else(|| {
                    aref.resource_id
                        .as_ref()
                        .and_then(|r| by_key.get(&format!("rid:{r}")).copied())
                })
        });

        if let Some(idx) = matched_idx {
            seen_existing_indices.insert(idx);
            let ex_id = ex_page.topology.nodes[idx].id.clone();
            ex_page.topology.nodes[idx].label = dn.label.clone();
            ex_page.topology.nodes[idx].aws_ref = dn.aws_ref.clone();
            id_remap.insert(dn.id.clone(), ex_id.clone());
            summary.matched_existing_nodes.push(ex_id);
        } else if !existing_nids.contains(&dn.id) {
            ex_page.topology.nodes.push(dn.clone());
            id_remap.insert(dn.id.clone(), dn.id.clone());
            summary.added_nodes.push(dn.id.clone());
        } else {
            id_remap.insert(dn.id.clone(), dn.id.clone());
        }
    }

    (seen_existing_indices, id_remap)
}

fn merge_edges(
    ex_page: &mut ArchitecturePage,
    disc_page: &ArchitecturePage,
    id_remap: &BTreeMap<String, String>,
) {
    let valid_endpoints: BTreeSet<String> = ex_page
        .topology
        .nodes
        .iter()
        .map(|n| n.id.clone())
        .chain(ex_page.topology.containers.iter().map(|c| c.id.clone()))
        .collect();
    let mut existing_edge_ids: BTreeSet<String> = ex_page
        .topology
        .edges
        .iter()
        .map(|e| e.id.clone())
        .collect();
    let mut existing_edge_pairs: BTreeSet<(String, String)> = ex_page
        .topology
        .edges
        .iter()
        .map(|e| (e.from.clone(), e.to.clone()))
        .collect();

    for de in &disc_page.topology.edges {
        let from = id_remap
            .get(&de.from)
            .cloned()
            .unwrap_or_else(|| de.from.clone());
        let to = id_remap
            .get(&de.to)
            .cloned()
            .unwrap_or_else(|| de.to.clone());
        if from == to
            || !valid_endpoints.contains(&from)
            || !valid_endpoints.contains(&to)
            || existing_edge_pairs.contains(&(from.clone(), to.clone()))
        {
            continue;
        }
        let mut edge_id = de.id.clone();
        if existing_edge_ids.contains(&edge_id) {
            for suffix in 2usize..=10_000 {
                let candidate = format!("{}_{suffix}", de.id);
                if !existing_edge_ids.contains(&candidate) {
                    edge_id = candidate;
                    break;
                }
            }
        }
        if !existing_edge_ids.insert(edge_id.clone()) {
            continue;
        }
        existing_edge_pairs.insert((from.clone(), to.clone()));
        let mut merged_edge = de.clone();
        merged_edge.id = edge_id;
        merged_edge.from = from;
        merged_edge.to = to;
        ex_page.topology.edges.push(merged_edge);
    }
}

fn count_pinned_overrides(page: &ArchitecturePage) -> usize {
    page.layout_overrides
        .nodes
        .values()
        .filter(|o| o.pinned)
        .count()
        + page
            .layout_overrides
            .containers
            .values()
            .filter(|o| o.pinned)
            .count()
}
