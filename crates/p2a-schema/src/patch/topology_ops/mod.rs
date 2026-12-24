mod containers_nodes;
mod edges_annotations;

use crate::error::SchemaError;
use crate::model::ArchitecturePage;
use crate::patch::types::{PatchConflict, TopologyOperation};

/// Single entrypoint dispatching one canonical topology operation onto a page.
pub(crate) fn apply_topology_op(
    page: &mut ArchitecturePage,
    op: &TopologyOperation,
    current_topo_fp: &str,
) -> Result<Option<PatchConflict>, SchemaError> {
    match op {
        TopologyOperation::AddContainer { container } => {
            containers_nodes::apply_add_container(page, container)?;
            Ok(None)
        }
        TopologyOperation::UpdateContainer { id, changes } => {
            containers_nodes::apply_update_container(page, id, changes)?;
            Ok(None)
        }
        TopologyOperation::DeleteContainer { id, cascade } => {
            containers_nodes::apply_delete_container(page, id, *cascade, current_topo_fp)
        }
        TopologyOperation::AddNode { node } => {
            containers_nodes::apply_add_node(page, node)?;
            Ok(None)
        }
        TopologyOperation::UpdateNode { id, changes } => {
            containers_nodes::apply_update_node(page, id, changes)?;
            Ok(None)
        }
        TopologyOperation::DeleteNode { id, cascade } => {
            containers_nodes::apply_delete_node(page, id, *cascade, current_topo_fp)
        }
        TopologyOperation::MoveNodeParent { id, parent } => {
            containers_nodes::apply_move_node_parent(page, id, parent)?;
            Ok(None)
        }
        TopologyOperation::AddEdge { edge } => {
            edges_annotations::apply_add_edge(page, edge)?;
            Ok(None)
        }
        TopologyOperation::UpdateEdge { id, changes } => {
            edges_annotations::apply_update_edge(page, id, changes)?;
            Ok(None)
        }
        TopologyOperation::DeleteEdge { id } => {
            edges_annotations::apply_delete_edge(page, id)?;
            Ok(None)
        }
        TopologyOperation::AddAnnotation { annotation } => {
            edges_annotations::apply_add_annotation(page, annotation)?;
            Ok(None)
        }
        TopologyOperation::UpdateAnnotation { id, changes } => {
            edges_annotations::apply_update_annotation(page, id, changes)?;
            Ok(None)
        }
        TopologyOperation::DeleteAnnotation { id } => {
            edges_annotations::apply_delete_annotation(page, id)?;
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::edges_annotations;
    use crate::layout::{EdgeLayoutOverride, Point2D};
    use crate::model::{ArchitecturePage, EdgeDirection, EdgeRelation, EdgeSemanticStyle};
    use crate::patch::types::EdgeChanges;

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
        assert!(edges_annotations::apply_update_edge(&mut page, "e1", &meta_changes).is_ok());
        assert!(page.layout_overrides.edges.contains_key("e1"));

        let swap_changes = EdgeChanges {
            from: Some("n2".to_string()),
            to: Some("n1".to_string()),
            ..Default::default()
        };
        assert!(edges_annotations::apply_update_edge(&mut page, "e1", &swap_changes).is_ok());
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
        assert!(edges_annotations::apply_update_edge(&mut page, "e1", &set_desc).is_ok());
        assert_eq!(
            page.topology.edges[0].description.as_deref(),
            Some("Bedrock Converse API")
        );
        assert!(page.layout_overrides.edges.contains_key("e1"));

        let omit_desc = EdgeChanges {
            label: Some(Some("Invoke".to_string())),
            ..Default::default()
        };
        assert!(edges_annotations::apply_update_edge(&mut page, "e1", &omit_desc).is_ok());
        assert_eq!(
            page.topology.edges[0].description.as_deref(),
            Some("Bedrock Converse API")
        );
        assert!(page.layout_overrides.edges.contains_key("e1"));

        let clear_desc = EdgeChanges {
            description: Some(None),
            ..Default::default()
        };
        assert!(edges_annotations::apply_update_edge(&mut page, "e1", &clear_desc).is_ok());
        assert_eq!(page.topology.edges[0].description, None);
        assert!(page.layout_overrides.edges.contains_key("e1"));
    }
}
