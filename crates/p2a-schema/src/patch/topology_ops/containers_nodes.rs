use std::collections::{BTreeSet, HashSet};

use crate::error::{error_codes, SchemaError};
use crate::model::{ArchitecturePage, Container, Node, Topology};
use crate::patch::types::{ConflictKind, ContainerChanges, NodeChanges, PatchConflict};

pub(crate) fn apply_add_container(
    page: &mut ArchitecturePage,
    container: &Container,
) -> Result<(), SchemaError> {
    if page
        .topology
        .containers
        .iter()
        .any(|c| c.id == container.id)
    {
        return Err(SchemaError::PatchRejected {
            code: error_codes::DUPLICATE_ID,
            message: format!("container '{}' already exists", container.id),
        });
    }
    page.topology.containers.push(container.clone());
    Ok(())
}

pub(crate) fn apply_update_container(
    page: &mut ArchitecturePage,
    id: &str,
    changes: &ContainerChanges,
) -> Result<(), SchemaError> {
    let target = page
        .topology
        .containers
        .iter_mut()
        .find(|c| c.id == id)
        .ok_or_else(|| SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("container '{id}' not found"),
        })?;
    if let Some(v) = &changes.kind {
        target.kind = v.clone();
    }
    if let Some(v) = &changes.label {
        target.label = v.clone();
    }
    if let Some(v) = &changes.subtitle {
        target.subtitle = v.clone();
    }
    if let Some(v) = &changes.parent {
        target.parent = v.clone();
    }
    if let Some(v) = &changes.icon_ref {
        target.icon_ref = v.clone();
    }
    if let Some(v) = &changes.border_style {
        target.border_style = *v;
    }
    if let Some(v) = &changes.metadata {
        target.metadata = v.clone();
    }
    if let Some(v) = &changes.iac {
        target.iac = v.clone();
    }
    if let Some(v) = &changes.aws_ref {
        target.aws_ref = v.clone();
    }
    Ok(())
}

pub(crate) fn apply_delete_container(
    page: &mut ArchitecturePage,
    id: &str,
    cascade: bool,
    current_topo_fp: &str,
) -> Result<Option<PatchConflict>, SchemaError> {
    if !page.topology.containers.iter().any(|c| c.id == id) {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("container '{id}' not found"),
        });
    }
    let descendants = collect_container_descendants(&page.topology, id);
    let attached_edges: Vec<String> = page
        .topology
        .edges
        .iter()
        .filter(|e| descendants.contains(&e.from) || descendants.contains(&e.to))
        .map(|e| e.id.clone())
        .collect();
    let has_dependents = descendants.len() > 1 || !attached_edges.is_empty();
    if has_dependents && !cascade {
        let mut affected: Vec<String> = descendants
            .into_iter()
            .filter(|x| x != id)
            .chain(attached_edges)
            .collect();
        affected.sort();
        return Ok(Some(PatchConflict {
            kind: ConflictKind::RequiresApproval,
            code: error_codes::PATCH_REQUIRES_APPROVAL.to_string(),
            message: format!(
                "deleting container '{id}' affects dependent children/edges; set cascade=true with approval"
            ),
            expected_fingerprint: None,
            current_fingerprint: Some(current_topo_fp.to_string()),
            affected_ids: affected,
        }));
    }
    let removed_node_ids: BTreeSet<String> = page
        .topology
        .nodes
        .iter()
        .filter(|n| descendants.contains(&n.id))
        .map(|n| n.id.clone())
        .collect();
    let removed_edge_ids: BTreeSet<String> = attached_edges.into_iter().collect();
    page.topology
        .containers
        .retain(|c| !descendants.contains(&c.id));
    page.topology.nodes.retain(|n| !descendants.contains(&n.id));
    page.topology
        .edges
        .retain(|e| !descendants.contains(&e.from) && !descendants.contains(&e.to));
    page.topology.annotations.retain(|a| {
        !a.parent.as_ref().is_some_and(|p| descendants.contains(p))
            && !a
                .attach_to
                .as_ref()
                .is_some_and(|t| descendants.contains(t))
    });
    let live_ann_ids: BTreeSet<String> = page
        .topology
        .annotations
        .iter()
        .map(|a| a.id.clone())
        .collect();
    page.layout_overrides
        .annotations
        .retain(|aid, _| live_ann_ids.contains(aid));
    page.layout_overrides
        .containers
        .retain(|cid, _| !descendants.contains(cid));
    page.layout_overrides
        .nodes
        .retain(|nid, _| !removed_node_ids.contains(nid));
    page.layout_overrides
        .edges
        .retain(|eid, _| !removed_edge_ids.contains(eid));
    Ok(None)
}

pub(crate) fn apply_add_node(page: &mut ArchitecturePage, node: &Node) -> Result<(), SchemaError> {
    if page.topology.nodes.iter().any(|n| n.id == node.id) {
        return Err(SchemaError::PatchRejected {
            code: error_codes::DUPLICATE_ID,
            message: format!("node '{}' already exists", node.id),
        });
    }
    page.topology.nodes.push(node.clone());
    Ok(())
}

pub(crate) fn apply_update_node(
    page: &mut ArchitecturePage,
    id: &str,
    changes: &NodeChanges,
) -> Result<(), SchemaError> {
    let target = page
        .topology
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .ok_or_else(|| SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("node '{id}' not found"),
        })?;
    if let Some(v) = &changes.kind {
        target.kind = v.clone();
    }
    if let Some(v) = &changes.label {
        target.label = v.clone();
    }
    if let Some(v) = &changes.subtitle {
        target.subtitle = v.clone();
    }
    if let Some(v) = &changes.parent {
        target.parent = v.clone();
    }
    if let Some(v) = &changes.catalog_ref {
        target.catalog_ref = v.clone();
    }
    if let Some(v) = &changes.icon_ref {
        target.icon_ref = v.clone();
    }
    if let Some(v) = &changes.metadata {
        target.metadata = v.clone();
    }
    if let Some(v) = &changes.iac {
        target.iac = v.clone();
    }
    if let Some(v) = &changes.pricing {
        target.pricing = v.clone();
    }
    if let Some(v) = &changes.simulation {
        target.simulation = v.clone();
    }
    if let Some(v) = &changes.aws_ref {
        target.aws_ref = v.clone();
    }
    if let Some(v) = &changes.custom_data {
        target.custom_data = v.clone();
    }
    Ok(())
}

pub(crate) fn apply_delete_node(
    page: &mut ArchitecturePage,
    id: &str,
    cascade: bool,
    current_topo_fp: &str,
) -> Result<Option<PatchConflict>, SchemaError> {
    if !page.topology.nodes.iter().any(|n| n.id == id) {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("node '{id}' not found"),
        });
    }
    let attached_edges: Vec<String> = page
        .topology
        .edges
        .iter()
        .filter(|e| e.from == id || e.to == id)
        .map(|e| e.id.clone())
        .collect();
    if !attached_edges.is_empty() && !cascade {
        return Ok(Some(PatchConflict {
            kind: ConflictKind::RequiresApproval,
            code: error_codes::PATCH_REQUIRES_APPROVAL.to_string(),
            message: format!(
                "deleting node '{id}' affects connected edge(s); set cascade=true with approval"
            ),
            expected_fingerprint: None,
            current_fingerprint: Some(current_topo_fp.to_string()),
            affected_ids: attached_edges,
        }));
    }
    let removed_edge_ids: BTreeSet<String> = attached_edges.into_iter().collect();
    page.topology.nodes.retain(|n| n.id != id);
    page.topology.edges.retain(|e| e.from != id && e.to != id);
    page.topology
        .annotations
        .retain(|a| a.attach_to.as_deref() != Some(id));
    let live_ann_ids: BTreeSet<String> = page
        .topology
        .annotations
        .iter()
        .map(|a| a.id.clone())
        .collect();
    page.layout_overrides
        .annotations
        .retain(|aid, _| live_ann_ids.contains(aid));
    page.layout_overrides.nodes.remove(id);
    page.layout_overrides
        .edges
        .retain(|eid, _| !removed_edge_ids.contains(eid));
    Ok(None)
}

pub(crate) fn apply_move_node_parent(
    page: &mut ArchitecturePage,
    id: &str,
    parent: &Option<String>,
) -> Result<(), SchemaError> {
    let target = page
        .topology
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .ok_or_else(|| SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("node '{id}' not found"),
        })?;
    target.parent = parent.clone();
    Ok(())
}

fn collect_container_descendants(topology: &Topology, root_container_id: &str) -> HashSet<String> {
    let mut result = HashSet::new();
    result.insert(root_container_id.to_string());

    let mut changed = true;
    while changed {
        changed = false;
        for c in &topology.containers {
            if let Some(parent) = &c.parent {
                if result.contains(parent) && result.insert(c.id.clone()) {
                    changed = true;
                }
            }
        }
    }

    for n in &topology.nodes {
        if let Some(parent) = &n.parent {
            if result.contains(parent) {
                result.insert(n.id.clone());
            }
        }
    }

    result
}
