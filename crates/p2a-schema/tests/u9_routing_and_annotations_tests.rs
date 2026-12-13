use p2a_schema::layout::{EdgeRoutingStyle, Point2D, PortAnchor, PortSide};
use p2a_schema::{
    apply_layout_patch, apply_topology_patch, fingerprint_full, fingerprint_layout,
    fingerprint_topology, parse_json, parse_yaml, to_canonical_yaml, validate_document, Annotation,
    AnnotationKind, LayoutOperation, LayoutPatch, PatchActor, PatchApplyOutcome, PatchSource,
    TopologyOperation, TopologyPatch,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn sample_doc() -> Result<p2a_schema::ArchitectureDocument, Box<dyn std::error::Error>> {
    Ok(parse_yaml(
        r##"
schema_version: 1
meta:
  id: "u9_schema_test"
  title: "U9 Schema Test"
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - { id: "n1", kind: "service", label: "API" }
        - { id: "n2", kind: "service", label: "Worker" }
      edges:
        - { id: "e1", from: "n1", to: "n2", label: "calls" }
      annotations:
        - { id: "note1", kind: "note", text: "Initial note", attach_to: "n1" }
"##,
    )?)
}

#[test]
fn edge_routing_style_round_trips_yaml_json_and_preserves_topology_fingerprint() -> TestResult {
    let mut doc = sample_doc()?;
    let base_topo_fp = fingerprint_topology(&doc)?;
    let base_full_fp = fingerprint_full(&doc)?;
    let base_layout_fp = fingerprint_layout(&doc)?;

    let style_patch = LayoutPatch {
        patch_kind: "layout".to_string(),
        patch_version: 1,
        document_revision: Some(doc.document_revision),
        target_page_id: "page_main".to_string(),
        base_full_fingerprint: base_full_fp,
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "u9-style-1".to_string(),
        },
        operations: vec![LayoutOperation::SetEdgeRoute {
            id: "e1".to_string(),
            source_port: Some(PortAnchor {
                side: PortSide::Right,
                offset: 0.5,
            }),
            target_port: Some(PortAnchor {
                side: PortSide::Left,
                offset: 0.5,
            }),
            waypoints: vec![Point2D { x: 180.0, y: 120.0 }],
            label_offset: Some(Point2D { x: 8.0, y: -4.0 }),
            color: Some("#0972d3".to_string()),
            routing_style: Some(EdgeRoutingStyle::Bezier),
            clear_routing_style: false,
        }],
    };

    doc = match apply_layout_patch(&doc, &style_patch)? {
        PatchApplyOutcome::Applied {
            document,
            topology_fingerprint,
            ..
        } => {
            assert_eq!(topology_fingerprint, base_topo_fp);
            *document
        }
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };

    assert_eq!(fingerprint_topology(&doc)?, base_topo_fp);
    assert_ne!(fingerprint_layout(&doc)?, base_layout_fp);

    let yaml = to_canonical_yaml(&doc)?;
    assert!(yaml.contains("routing_style: bezier"));
    let reparsed_yaml = parse_yaml(&yaml)?;
    assert_eq!(
        reparsed_yaml.pages[0].layout_overrides.edges["e1"].routing_style,
        Some(EdgeRoutingStyle::Bezier)
    );

    let json = serde_json::to_string(&doc)?;
    let reparsed_json = parse_json(&json)?;
    assert_eq!(
        reparsed_json.pages[0].layout_overrides.edges["e1"].routing_style,
        Some(EdgeRoutingStyle::Bezier)
    );

    // Waypoint edit omitting routing_style must preserve existing routing_style!
    let waypoint_only_json = serde_json::json!({
        "patch_kind": "layout",
        "patch_version": 1,
        "document_revision": doc.document_revision,
        "target_page_id": "page_main",
        "base_full_fingerprint": fingerprint_full(&doc)?,
        "source": { "actor": "canvas", "request_id": "u9-wp-1" },
        "operations": [{
            "op": "set_edge_route",
            "id": "e1",
            "source_port": { "side": "right", "offset": 0.5 },
            "target_port": { "side": "left", "offset": 0.5 },
            "waypoints": [{ "x": 220.0, "y": 140.0 }],
            "label_offset": { "x": 8.0, "y": -4.0 },
            "color": "#0972d3"
        }]
    });
    let wp_patch: LayoutPatch = serde_json::from_value(waypoint_only_json)?;
    doc = match apply_layout_patch(&doc, &wp_patch)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };
    let ov = &doc.pages[0].layout_overrides.edges["e1"];
    assert_eq!(ov.routing_style, Some(EdgeRoutingStyle::Bezier));
    assert_eq!(ov.waypoints, vec![Point2D { x: 220.0, y: 140.0 }]);
    assert_eq!(fingerprint_topology(&doc)?, base_topo_fp);

    // Clear routing_style back to page default while preserving waypoints.
    let clear_style_json = serde_json::json!({
        "patch_kind": "layout",
        "patch_version": 1,
        "document_revision": doc.document_revision,
        "target_page_id": "page_main",
        "base_full_fingerprint": fingerprint_full(&doc)?,
        "source": { "actor": "canvas", "request_id": "u9-clear-1" },
        "operations": [{
            "op": "set_edge_route",
            "id": "e1",
            "source_port": { "side": "right", "offset": 0.5 },
            "target_port": { "side": "left", "offset": 0.5 },
            "waypoints": [{ "x": 220.0, "y": 140.0 }],
            "label_offset": { "x": 8.0, "y": -4.0 },
            "color": "#0972d3",
            "clear_routing_style": true
        }]
    });
    let clear_patch: LayoutPatch = serde_json::from_value(clear_style_json)?;
    doc = match apply_layout_patch(&doc, &clear_patch)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };
    let ov_after_clear = &doc.pages[0].layout_overrides.edges["e1"];
    assert_eq!(ov_after_clear.routing_style, None);
    assert_eq!(
        ov_after_clear.waypoints,
        vec![Point2D { x: 220.0, y: 140.0 }]
    );
    assert_eq!(fingerprint_topology(&doc)?, base_topo_fp);
    Ok(())
}

#[test]
fn pin_and_delete_annotation_keeps_overrides_clean() -> TestResult {
    let mut doc = sample_doc()?;
    let topo_fp = fingerprint_topology(&doc)?;
    let add_legend = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(doc.document_revision),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: topo_fp,
        base_full_fingerprint: None,
        summary: "Add legend".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "u9-ann-add".to_string(),
        },
        operations: vec![TopologyOperation::AddAnnotation {
            annotation: Annotation {
                id: "legend_1".to_string(),
                kind: AnnotationKind::Legend,
                text: "Blue = Traffic\nOrange = Queue".to_string(),
                attach_to: None,
                parent: None,
            },
        }],
    };
    doc = match apply_topology_patch(&doc, &add_legend)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };

    let topo_after_add = fingerprint_topology(&doc)?;
    let pin_patch = LayoutPatch {
        patch_kind: "layout".to_string(),
        patch_version: 1,
        document_revision: Some(doc.document_revision),
        target_page_id: "page_main".to_string(),
        base_full_fingerprint: fingerprint_full(&doc)?,
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "u9-ann-pin".to_string(),
        },
        operations: vec![LayoutOperation::PinAnnotation {
            id: "legend_1".to_string(),
            position: Point2D { x: 420.0, y: 260.0 },
            size: None,
            layer_id: None,
        }],
    };
    doc = match apply_layout_patch(&doc, &pin_patch)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };
    // PinAnnotation must NOT change topology fingerprint.
    assert_eq!(fingerprint_topology(&doc)?, topo_after_add);
    assert!(doc.pages[0]
        .layout_overrides
        .annotations
        .contains_key("legend_1"));

    let del_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(doc.document_revision),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: topo_after_add,
        base_full_fingerprint: None,
        summary: "Delete legend".to_string(),
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "u9-ann-del".to_string(),
        },
        operations: vec![TopologyOperation::DeleteAnnotation {
            id: "legend_1".to_string(),
        }],
    };
    doc = match apply_topology_patch(&doc, &del_patch)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };
    assert!(!doc.pages[0]
        .layout_overrides
        .annotations
        .contains_key("legend_1"));
    let report = validate_document(&doc);
    assert!(!report.has_errors());
    assert_eq!(report.warnings().count(), 0);
    Ok(())
}
