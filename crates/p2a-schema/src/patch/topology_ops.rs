use std::collections::{BTreeSet, HashSet};

use crate::error::{error_codes, SchemaError};
use crate::model::{Annotation, ArchitecturePage, Container, Edge, Node, Topology};
use crate::patch::types::{
    AnnotationChanges, ConflictKind, ContainerChanges, EdgeChanges, NodeChanges, PatchConflict,
};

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

pub(crate) fn apply_add_edge(page: &mut ArchitecturePage, edge: &Edge) -> Result<(), SchemaError> {
    if page.topology.edges.iter().any(|e| e.id == edge.id) {
        return Err(SchemaError::PatchRejected {
            code: error_codes::DUPLICATE_ID,
            message: format!("edge '{}' already exists", edge.id),
        });
    }
    page.topology.edges.push(edge.clone());
    Ok(())
}

pub(crate) fn apply_update_edge(
    page: &mut ArchitecturePage,
    id: &str,
    changes: &EdgeChanges,
) -> Result<(), SchemaError> {
    let mut endpoints_changed = false;
    let target = page
        .topology
        .edges
        .iter_mut()
        .find(|e| e.id == id)
        .ok_or_else(|| SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("edge '{id}' not found"),
        })?;
    if let Some(v) = &changes.from {
        if *v != target.from {
            endpoints_changed = true;
        }
        target.from = v.clone();
    }
    if let Some(v) = &changes.to {
        if *v != target.to {
            endpoints_changed = true;
        }
        target.to = v.clone();
    }
    if let Some(v) = &changes.label {
        target.label = v.clone();
    }
    if let Some(v) = &changes.description {
        target.description = v.clone();
    }
    if let Some(v) = changes.direction {
        target.direction = v;
    }
    if let Some(v) = &changes.relation {
        target.relation = *v;
    }
    if let Some(v) = &changes.style {
        target.style = v.clone();
    }
    if let Some(v) = &changes.iac_dependency {
        target.iac_dependency = *v;
    }
    if let Some(v) = &changes.simulation_action {
        target.simulation_action = v.clone();
    }
    if endpoints_changed {
        page.layout_overrides.edges.remove(id);
    }
    Ok(())
}

pub(crate) fn apply_delete_edge(page: &mut ArchitecturePage, id: &str) -> Result<(), SchemaError> {
    let before = page.topology.edges.len();
    page.topology.edges.retain(|e| e.id != id);
    if page.topology.edges.len() == before {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("edge '{id}' not found"),
        });
    }
    Ok(())
}

pub(crate) fn apply_add_annotation(
    page: &mut ArchitecturePage,
    annotation: &Annotation,
) -> Result<(), SchemaError> {
    if page
        .topology
        .annotations
        .iter()
        .any(|a| a.id == annotation.id)
    {
        return Err(SchemaError::PatchRejected {
            code: error_codes::DUPLICATE_ID,
            message: format!("annotation '{}' already exists", annotation.id),
        });
    }
    page.topology.annotations.push(annotation.clone());
    Ok(())
}

pub(crate) fn apply_update_annotation(
    page: &mut ArchitecturePage,
    id: &str,
    changes: &AnnotationChanges,
) -> Result<(), SchemaError> {
    let target = page
        .topology
        .annotations
        .iter_mut()
        .find(|a| a.id == id)
        .ok_or_else(|| SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("annotation '{id}' not found"),
        })?;
    if let Some(v) = changes.kind {
        target.kind = v;
    }
    if let Some(v) = &changes.text {
        target.text = v.clone();
    }
    if let Some(v) = &changes.attach_to {
        target.attach_to = v.clone();
    }
    if let Some(v) = &changes.parent {
        target.parent = v.clone();
    }
    Ok(())
}

pub(crate) fn apply_delete_annotation(
    page: &mut ArchitecturePage,
    id: &str,
) -> Result<(), SchemaError> {
    let before = page.topology.annotations.len();
    page.topology.annotations.retain(|a| a.id != id);
    if page.topology.annotations.len() == before {
        return Err(SchemaError::PatchRejected {
            code: error_codes::PATCH_INVALID_OPERATION,
            message: format!("annotation '{id}' not found"),
        });
    }
    page.layout_overrides.annotations.remove(id);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{EdgeLayoutOverride, Point2D};
    use crate::model::{EdgeDirection, EdgeRelation, EdgeSemanticStyle};

    fn sample_page() -> ArchitecturePage {
        let mut page: ArchitecturePage = serde_json::from_str(
            r#"{
                "id": "p1",
                "name": "Main",
                "topology": {
                    "nodes": [
                        { "id": "n1", "kind": "service", "label": "A" },
                        { "id": "n2", "kind": "service", "label": "B" }
                    ],
                    "edges": [
                        { "id": "e1", "from": "n1", "to": "n2", "direction": "one_way" }
                    ]
                }
            }"#,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
        page.layout_overrides.edges.insert(
            "e1".to_string(),
            EdgeLayoutOverride {
                waypoints: vec![Point2D { x: 100.0, y: 120.0 }],
                ..Default::default()
            },
        );
        page
    }

    #[test]
    fn apply_update_edge_clears_waypoints_only_when_endpoints_change() {
        let mut page = sample_page();
        let meta_changes = EdgeChanges {
            label: Some(Some("HTTPS".to_string())),
            direction: Some(EdgeDirection::Bidirectional),
            relation: Some(Some(EdgeRelation::Traffic)),
            style: Some(Some(EdgeSemanticStyle {
                dashed: true,
                ..Default::default()
            })),
            ..Default::default()
        };
        assert!(apply_update_edge(&mut page, "e1", &meta_changes).is_ok());
        assert!(page.layout_overrides.edges.contains_key("e1"));

        let swap_changes = EdgeChanges {
            from: Some("n2".to_string()),
            to: Some("n1".to_string()),
            ..Default::default()
        };
        assert!(apply_update_edge(&mut page, "e1", &swap_changes).is_ok());
        assert_eq!(page.topology.edges[0].from, "n2");
        assert_eq!(page.topology.edges[0].to, "n1");
        assert!(!page.layout_overrides.edges.contains_key("e1"));
    }

    #[test]
    fn apply_update_edge_description_omitted_set_clear_preserves_waypoints() {
        let mut page = sample_page();
        let set_desc = EdgeChanges {
            description: Some(Some("Bedrock Converse API".to_string())),
            ..Default::default()
        };
        assert!(apply_update_edge(&mut page, "e1", &set_desc).is_ok());
        assert_eq!(
            page.topology.edges[0].description.as_deref(),
            Some("Bedrock Converse API")
        );
        assert!(page.layout_overrides.edges.contains_key("e1"));

        let omit_desc = EdgeChanges {
            label: Some(Some("Invoke".to_string())),
            ..Default::default()
        };
        assert!(apply_update_edge(&mut page, "e1", &omit_desc).is_ok());
        assert_eq!(
            page.topology.edges[0].description.as_deref(),
            Some("Bedrock Converse API")
        );
        assert!(page.layout_overrides.edges.contains_key("e1"));

        let clear_desc = EdgeChanges {
            description: Some(None),
            ..Default::default()
        };
        assert!(apply_update_edge(&mut page, "e1", &clear_desc).is_ok());
        assert_eq!(page.topology.edges[0].description, None);
        assert!(page.layout_overrides.edges.contains_key("e1"));
    }
}
