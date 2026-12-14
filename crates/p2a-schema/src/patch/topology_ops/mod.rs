mod containers_nodes;
mod edges_annotations;

pub(crate) use containers_nodes::{
    apply_add_container, apply_add_node, apply_delete_container, apply_delete_node,
    apply_move_node_parent, apply_update_container, apply_update_node,
};
pub(crate) use edges_annotations::{
    apply_add_annotation, apply_add_edge, apply_delete_annotation, apply_delete_edge,
    apply_update_annotation, apply_update_edge,
};

#[cfg(test)]
mod tests {
    use super::*;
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
