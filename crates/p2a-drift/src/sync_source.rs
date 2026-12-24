//! Approval-gated IaC/AWS -> Diagram `TopologyPatch` proposal builder (§6 C8).

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::patch::{
    ContainerChanges, NodeChanges, PatchActor, PatchSource, TopologyOperation, TopologyPatch,
};
use p2a_schema::{
    canonicalize_document, fingerprint_topology, ArchitectureDocument, Container, Edge, Node,
};

use crate::error::DriftError;
use crate::model::{DriftKind, DriftReport, SourceToDiagramProposal};
use crate::normalize::{
    extract_container_identity, extract_node_identity, filter_semantic_props, semantic_aliases_for,
    TRACKED_SEMANTIC_FIELDS,
};
use crate::sync::proposal_hash;

fn allocate_unique_id(preferred: &str, used: &mut BTreeSet<String>) -> String {
    if used.insert(preferred.to_string()) {
        return preferred.to_string();
    }
    let mut idx = 2usize;
    loop {
        let candidate = format!("{preferred}_sync{idx}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        idx = idx.saturating_add(1);
    }
}

fn edge_relation_key(e: &Edge) -> String {
    e.relation
        .map(|r| format!("{r:?}").to_ascii_lowercase())
        .unwrap_or_else(|| "traffic".to_string())
}

fn merged_semantic_metadata(
    existing: &BTreeMap<String, serde_json::Value>,
    src: &BTreeMap<String, serde_json::Value>,
) -> BTreeMap<String, serde_json::Value> {
    let mut merged = existing.clone();
    for key in TRACKED_SEMANTIC_FIELDS {
        merged.remove(*key);
        for alias in semantic_aliases_for(key) {
            merged.remove(*alias);
        }
    }
    merged.extend(filter_semantic_props(src));
    merged
}

/// Proposes an approval-gated IaC/AWS -> Diagram `TopologyPatch` (§6 C8).
///
/// Guarantees:
/// 1. Missing resources (`RemovedFromSource`) are NEVER auto-deleted; they stay in `stale_candidates_preserved`.
/// 2. User-pinned `layout_overrides` are preserved 100% (`layout_pins_preserved = true`).
/// 3. Missing containers (`VPC`/`Subnet`/etc.) are emitted in parent-before-child topological order
///    BEFORE nodes referencing them, with dangling parents cleared safely.
/// 4. Missing semantic edges between mapped endpoints are emitted after nodes.
pub fn propose_source_to_diagram_patch(
    diagram_doc: &ArchitectureDocument,
    source_doc: &ArchitectureDocument,
    drift: &DriftReport,
    actor: PatchActor,
) -> Result<SourceToDiagramProposal, DriftError> {
    let diag_canon = canonicalize_document(diagram_doc);
    let base_fp = fingerprint_topology(&diag_canon).map_err(|e| DriftError::FingerprintFailed {
        reason: e.to_string(),
    })?;
    let target_page = diag_canon.pages.first();
    let target_page_id = target_page
        .map(|p| p.id.clone())
        .unwrap_or_else(|| "page_main".to_string());

    let src_nodes_by_id: BTreeMap<&str, &Node> = source_doc
        .pages
        .iter()
        .flat_map(|p| p.topology.nodes.iter())
        .map(|n| (n.id.as_str(), n))
        .collect();
    let src_nodes_by_identity: BTreeMap<String, &Node> = source_doc
        .pages
        .iter()
        .flat_map(|p| p.topology.nodes.iter())
        .map(|n| (extract_node_identity(n).0, n))
        .collect();
    let src_containers_by_id: BTreeMap<&str, &Container> = source_doc
        .pages
        .iter()
        .flat_map(|p| p.topology.containers.iter())
        .map(|c| (c.id.as_str(), c))
        .collect();
    let src_containers_by_identity: BTreeMap<String, &Container> = source_doc
        .pages
        .iter()
        .flat_map(|p| p.topology.containers.iter())
        .map(|c| (extract_container_identity(c).0, c))
        .collect();

    let mut diag_nodes_by_id: BTreeMap<&str, &Node> = BTreeMap::new();
    let mut diag_containers_by_id: BTreeMap<&str, &Container> = BTreeMap::new();
    let mut diag_containers_by_identity: BTreeMap<String, &Container> = BTreeMap::new();
    let mut diag_nodes_by_identity: BTreeMap<String, &Node> = BTreeMap::new();
    let mut known_container_ids: BTreeSet<String> = BTreeSet::new();
    let mut known_element_ids: BTreeSet<String> = BTreeSet::new();

    if let Some(page) = target_page {
        for c in &page.topology.containers {
            diag_containers_by_id.insert(c.id.as_str(), c);
            diag_containers_by_identity.insert(extract_container_identity(c).0, c);
            known_container_ids.insert(c.id.clone());
            known_element_ids.insert(c.id.clone());
        }
        for n in &page.topology.nodes {
            diag_nodes_by_id.insert(n.id.as_str(), n);
            diag_nodes_by_identity.insert(extract_node_identity(n).0, n);
            known_element_ids.insert(n.id.clone());
        }
    }

    let mut src_to_target_id: BTreeMap<String, String> = BTreeMap::new();
    if known_container_ids.contains("aws_cloud") {
        src_to_target_id.insert("aws_cloud".to_string(), "aws_cloud".to_string());
    }
    for (id, c) in &src_containers_by_id {
        let ident = extract_container_identity(c).0;
        if let Some(existing) = diag_containers_by_identity.get(&ident) {
            src_to_target_id.insert((*id).to_string(), existing.id.clone());
        }
    }
    for (id, n) in &src_nodes_by_id {
        let ident = extract_node_identity(n).0;
        if let Some(existing) = diag_nodes_by_identity.get(&ident) {
            src_to_target_id.insert((*id).to_string(), existing.id.clone());
        }
    }

    let mut stale_candidates_preserved = Vec::new();
    let mut added_nodes: Vec<&Node> = Vec::new();
    let mut container_updates: Vec<(String, &Container)> = Vec::new();
    let mut node_updates: Vec<(String, &Node)> = Vec::new();
    let mut containers_to_add: BTreeSet<String> = BTreeSet::new();

    for item in &drift.items {
        let src_container = src_containers_by_id
            .get(item.element_id.as_str())
            .copied()
            .or_else(|| {
                src_containers_by_identity
                    .get(item.identity_key.as_str())
                    .copied()
            });
        let src_node = src_nodes_by_id
            .get(item.element_id.as_str())
            .copied()
            .or_else(|| {
                src_nodes_by_identity
                    .get(item.identity_key.as_str())
                    .copied()
            });
        match item.kind {
            DriftKind::AddedInSource => {
                if let Some(c) = src_container {
                    if !(c.id == "aws_cloud" && known_container_ids.contains("aws_cloud")) {
                        containers_to_add.insert(c.id.clone());
                    }
                } else if let Some(node) = src_node {
                    added_nodes.push(node);
                }
            }
            DriftKind::ChangedInSource | DriftKind::Conflict => {
                if src_container.is_some() && src_node.is_none() {
                    if let Some(c) = src_container {
                        if !(c.id == "aws_cloud" && known_container_ids.contains("aws_cloud")) {
                            container_updates.push((item.element_id.clone(), c));
                        }
                    }
                } else if let Some(src_n) = src_node {
                    node_updates.push((item.element_id.clone(), src_n));
                }
            }
            DriftKind::RemovedFromSource => {
                // CRITICAL INVARIANT (§6 C8): never emit destructive delete automatically!
                stale_candidates_preserved.push(item.element_id.clone());
            }
            DriftKind::ChangedInDiagram | DriftKind::Unknown => {}
        }
    }

    // Pull in missing ancestor containers referenced by added nodes or added containers.
    let mut stack: Vec<String> = containers_to_add.iter().cloned().collect();
    for node in &added_nodes {
        if let Some(p) = &node.parent {
            stack.push(p.clone());
        }
    }
    while let Some(cid) = stack.pop() {
        if cid == "aws_cloud" && known_container_ids.contains("aws_cloud") {
            continue;
        }
        let Some(c) = src_containers_by_id.get(cid.as_str()).copied() else {
            continue;
        };
        if src_to_target_id
            .get(&c.id)
            .is_some_and(|mapped| known_container_ids.contains(mapped))
        {
            continue;
        }
        if containers_to_add.insert(c.id.clone()) {
            if let Some(parent) = &c.parent {
                stack.push(parent.clone());
            }
        }
    }

    let mut ops = Vec::new();

    // Pass 1: Containers (AddContainer in parent-before-child order, then UpdateContainer).
    let mut pending_containers: BTreeMap<String, &Container> = containers_to_add
        .into_iter()
        .filter_map(|cid| {
            src_containers_by_id
                .get(cid.as_str())
                .copied()
                .map(|c| (cid, c))
        })
        .collect();
    let mut pending_target_ids: BTreeMap<String, String> = pending_containers
        .keys()
        .map(|cid| {
            let target_id = allocate_unique_id(cid, &mut known_element_ids);
            (cid.clone(), target_id)
        })
        .collect();

    while !pending_containers.is_empty() {
        let ready_key = pending_containers
            .iter()
            .find(|(_, c)| match &c.parent {
                None => true,
                Some(p) => {
                    (p == "aws_cloud" && known_container_ids.contains("aws_cloud"))
                        || src_to_target_id
                            .get(p)
                            .is_some_and(|mapped| known_container_ids.contains(mapped))
                }
            })
            .map(|(k, _)| k.clone());

        let (key, mut container, force_detach) = match ready_key {
            Some(k) => match pending_containers.remove(&k) {
                Some(c) => (k, c.clone(), false),
                None => break,
            },
            None => {
                let Some(k) = pending_containers.keys().next().cloned() else {
                    break;
                };
                match pending_containers.remove(&k) {
                    Some(c) => (k, c.clone(), true),
                    None => break,
                }
            }
        };

        let target_id = pending_target_ids
            .remove(&key)
            .unwrap_or_else(|| container.id.clone());
        container.id = target_id.clone();
        container.parent = if force_detach {
            None
        } else {
            container
                .parent
                .as_ref()
                .and_then(|p| src_to_target_id.get(p).cloned())
                .filter(|p| known_container_ids.contains(p))
        };
        src_to_target_id.insert(key, target_id.clone());
        known_container_ids.insert(target_id);
        ops.push(TopologyOperation::AddContainer { container });
    }

    for (element_id, src_c) in container_updates {
        let target_id = src_to_target_id
            .get(&src_c.id)
            .cloned()
            .unwrap_or_else(|| element_id.clone());
        let Some(existing) = diag_containers_by_id.get(target_id.as_str()).copied() else {
            continue;
        };
        let merged_meta = merged_semantic_metadata(&existing.metadata, &src_c.metadata);
        ops.push(TopologyOperation::UpdateContainer {
            id: target_id,
            changes: ContainerChanges {
                metadata: Some(merged_meta),
                ..Default::default()
            },
        });
    }

    // Pass 2: Nodes (AddNode with safe parent mapping, then UpdateNode).
    for src_node in added_nodes {
        let mut node = src_node.clone();
        let target_id = allocate_unique_id(&node.id, &mut known_element_ids);
        node.id = target_id.clone();
        node.parent = node
            .parent
            .as_ref()
            .and_then(|p| src_to_target_id.get(p).cloned())
            .filter(|p| known_container_ids.contains(p));
        src_to_target_id.insert(src_node.id.clone(), target_id.clone());
        ops.push(TopologyOperation::AddNode { node });
    }

    for (element_id, src_node) in node_updates {
        let existing_meta = diag_nodes_by_id
            .get(element_id.as_str())
            .map(|n| n.metadata.clone())
            .unwrap_or_default();
        let merged_meta = merged_semantic_metadata(&existing_meta, &src_node.metadata);
        ops.push(TopologyOperation::UpdateNode {
            id: element_id,
            changes: NodeChanges {
                label: None,
                metadata: Some(merged_meta),
                ..Default::default()
            },
        });
    }

    // Pass 3: Edges between mapped endpoints (deduplicated against existing diagram edges).
    let mut existing_edge_sigs: BTreeSet<(String, String, String)> = BTreeSet::new();
    let mut used_edge_ids: BTreeSet<String> = BTreeSet::new();
    if let Some(page) = target_page {
        for e in &page.topology.edges {
            existing_edge_sigs.insert((e.from.clone(), e.to.clone(), edge_relation_key(e)));
            used_edge_ids.insert(e.id.clone());
        }
    }
    for page in &source_doc.pages {
        for src_edge in &page.topology.edges {
            let Some(from) = src_to_target_id.get(&src_edge.from).cloned() else {
                continue;
            };
            let Some(to) = src_to_target_id.get(&src_edge.to).cloned() else {
                continue;
            };
            if from == to || !known_element_ids.contains(&from) || !known_element_ids.contains(&to)
            {
                continue;
            }
            let sig = (from.clone(), to.clone(), edge_relation_key(src_edge));
            if !existing_edge_sigs.insert(sig) {
                continue;
            }
            let mut edge = src_edge.clone();
            let mut edge_id = allocate_unique_id(&edge.id, &mut used_edge_ids);
            while known_element_ids.contains(&edge_id) {
                edge_id = allocate_unique_id(&edge_id, &mut used_edge_ids);
            }
            known_element_ids.insert(edge_id.clone());
            edge.id = edge_id;
            edge.from = from;
            edge.to = to;
            ops.push(TopologyOperation::AddEdge { edge });
        }
    }

    let proposal_id = proposal_hash("diag_prop", &base_fp, &drift.source_fingerprint);
    let patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(diag_canon.document_revision),
        target_page_id,
        base_topology_fingerprint: base_fp.clone(),
        base_full_fingerprint: None,
        summary: format!(
            "Sync {} drift item(s) from {} ({}); {} stale candidate(s) preserved",
            ops.len(),
            drift.source_kind.as_str(),
            drift.source_id,
            stale_candidates_preserved.len()
        ),
        source: PatchSource {
            actor,
            provider: Some("p2a-drift".to_string()),
            request_id: proposal_id.clone(),
        },
        operations: ops,
    };

    Ok(SourceToDiagramProposal {
        proposal_id,
        document_id: diag_canon.meta.id,
        document_revision: diag_canon.document_revision,
        base_topology_fingerprint: base_fp,
        source_kind: drift.source_kind,
        source_id: drift.source_id.clone(),
        topology_patch: patch,
        stale_candidates_preserved,
        layout_pins_preserved: true,
        requires_approval: true,
    })
}
