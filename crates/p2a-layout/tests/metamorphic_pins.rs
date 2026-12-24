use p2a_layout::codes;
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions, RouteOrigin};
use p2a_schema::layout::{
    ContainerLayoutOverride, EdgeLayoutOverride, Layer, NodeLayoutOverride, Point2D,
};
use p2a_schema::patch::{
    apply_layout_patch, apply_topology_patch, LayoutOperation, LayoutPatch, PatchActor,
    PatchApplyOutcome, PatchSource, TopologyOperation, TopologyPatch,
};
use p2a_schema::{fingerprint_topology, parse_yaml, Node, NodeKind};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn topology_patch_preserves_pinned_geometry_bit_for_bit() -> TestResult {
    let raw = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    let mut doc = parse_yaml(raw)?;

    // Pin two nodes at explicit coordinates.
    doc.pages[0].layout_overrides.nodes.insert(
        "users".to_string(),
        NodeLayoutOverride {
            x: Some(40.0),
            y: Some(120.0),
            pinned: true,
            ..NodeLayoutOverride::default()
        },
    );
    doc.pages[0].layout_overrides.nodes.insert(
        "appsync".to_string(),
        NodeLayoutOverride {
            x: Some(900.0),
            y: Some(280.0),
            pinned: true,
            ..NodeLayoutOverride::default()
        },
    );

    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();
    let before = layout_page(&doc, "page_main", &opts, &measurer, &|| false)?;
    assert_eq!(before.nodes["users"].body_rect.x, 40);
    assert_eq!(before.nodes["users"].body_rect.y, 120);
    assert_eq!(before.nodes["appsync"].body_rect.x, 900);
    assert_eq!(before.nodes["appsync"].body_rect.y, 280);

    // Apply a TopologyPatch adding a new node (ElastiCache inside priv_subnet).
    let base_fp = fingerprint_topology(&doc)?;
    let patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(doc.document_revision),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: base_fp,
        base_full_fingerprint: None,
        summary: "Add ElastiCache node".to_string(),
        source: PatchSource {
            actor: PatchActor::Ai,
            provider: Some("test-provider".to_string()),
            request_id: "req_1".to_string(),
        },
        operations: vec![TopologyOperation::AddNode {
            node: Node {
                id: "elasticache".to_string(),
                kind: NodeKind::Service,
                label: "Amazon ElastiCache".to_string(),
                subtitle: None,
                parent: Some("priv_subnet".to_string()),
                catalog_ref: None,
                icon_ref: None,
                metadata: Default::default(),
                iac: None,
                pricing: None,
                simulation: None,
                aws_ref: None,
                custom_data: Default::default(),
            },
        }],
    };
    let doc_after = match apply_topology_patch(&doc, &patch)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        other => return Err(format!("expected patch applied, got {other:?}").into()),
    };

    let after = layout_page(&doc_after, "page_main", &opts, &measurer, &|| false)?;
    assert_eq!(
        after.nodes["users"].body_rect, before.nodes["users"].body_rect,
        "pinned node 'users' must never move after TopologyPatch"
    );
    assert_eq!(
        after.nodes["appsync"].body_rect, before.nodes["appsync"].body_rect,
        "pinned node 'appsync' must never move after TopologyPatch"
    );
    assert!(after.nodes.contains_key("elasticache"));
    Ok(())
}

#[test]
fn layout_patch_keeps_topology_fingerprint_and_other_pins_unchanged() -> TestResult {
    let mut doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "lp_test", title: "LayoutPatch" }
pages:
  - id: "p1"
    name: "P1"
    topology:
      nodes:
        - { id: "n1", label: "Node 1" }
        - { id: "n2", label: "Node 2" }
      edges:
        - { id: "e1", from: "n1", to: "n2" }
"#,
    )?;
    doc.pages[0].layout_overrides.nodes.insert(
        "n1".to_string(),
        NodeLayoutOverride {
            x: Some(48.0),
            y: Some(64.0),
            pinned: true,
            ..NodeLayoutOverride::default()
        },
    );

    let topo_before = fingerprint_topology(&doc)?;
    let full_before = p2a_schema::fingerprint_full(&doc)?;
    let measurer = ApproxTextMeasurer;
    let res_before = layout_page(&doc, "p1", &LayoutOptions::default(), &measurer, &|| false)?;

    let lp = LayoutPatch {
        patch_kind: "layout".to_string(),
        patch_version: 1,
        document_revision: Some(doc.document_revision),
        target_page_id: "p1".to_string(),
        base_full_fingerprint: full_before,
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "req_lp_1".to_string(),
        },
        operations: vec![LayoutOperation::PinNode {
            id: "n2".to_string(),
            position: Point2D { x: 320.0, y: 64.0 },
            size: None,
            label_position: None,
            layer_id: None,
        }],
    };
    let doc_after = match apply_layout_patch(&doc, &lp)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        other => return Err(format!("expected layout patch applied, got {other:?}").into()),
    };

    assert_eq!(fingerprint_topology(&doc_after)?, topo_before);
    let res_after = layout_page(
        &doc_after,
        "p1",
        &LayoutOptions::default(),
        &measurer,
        &|| false,
    )?;
    assert_eq!(
        res_after.nodes["n1"].body_rect,
        res_before.nodes["n1"].body_rect
    );
    assert_eq!(res_after.nodes["n2"].body_rect.x, 320);
    assert_eq!(res_after.nodes["n2"].body_rect.y, 64);
    assert!(res_after.quality.hard.is_clean());
    Ok(())
}

#[test]
fn orphan_overrides_are_ignored_and_preserved_and_pinned_container_expands_for_pinned_child(
) -> TestResult {
    let mut doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "pin_expand", title: "PinExpand" }
pages:
  - id: "p1"
    name: "P1"
    topology:
      containers:
        - { id: "box1", kind: "component_group", label: "Box 1" }
      nodes:
        - { id: "n1", label: "Inside Node", parent: "box1" }
        - { id: "n2", label: "Sibling Node", parent: "box1" }
      edges: []
"#,
    )?;

    // Orphan override (non-existent node ID)
    doc.pages[0].layout_overrides.nodes.insert(
        "ghost_node".to_string(),
        NodeLayoutOverride {
            x: Some(100.0),
            y: Some(100.0),
            pinned: true,
            ..NodeLayoutOverride::default()
        },
    );
    // Pinned container with small override w/h, and pinned child placed outside its initial box.
    doc.pages[0].layout_overrides.containers.insert(
        "box1".to_string(),
        ContainerLayoutOverride {
            x: Some(40.0),
            y: Some(40.0),
            w: Some(80.0),
            h: Some(80.0),
            pinned: true,
            locked: true,
            ..ContainerLayoutOverride::default()
        },
    );
    doc.pages[0].layout_overrides.nodes.insert(
        "n1".to_string(),
        NodeLayoutOverride {
            x: Some(500.0),
            y: Some(300.0),
            pinned: true,
            ..NodeLayoutOverride::default()
        },
    );

    let before_doc = doc.clone();
    let res = layout_page(
        &doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    // Document untouched (orphan override never deleted).
    assert_eq!(doc, before_doc);
    assert!(doc.pages[0]
        .layout_overrides
        .nodes
        .contains_key("ghost_node"));

    // Diagnostics report orphan, grown size, and pinned container expansion.
    assert!(res
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_ORPHAN_OVERRIDE));
    assert!(res
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_PINNED_SIZE_GROWN));
    assert!(res
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_CONTAINER_PIN_EXPANDED));

    // Pinned node wins (stays at 500, 300) and container expands to enclose it!
    assert_eq!(res.nodes["n1"].body_rect.x, 500);
    assert_eq!(res.nodes["n1"].body_rect.y, 300);
    assert!(res.containers["box1"]
        .outer_rect
        .contains_rect(res.nodes["n1"].total_bounds()));
    assert_eq!(res.quality.hard.containment_violations, 0);
    Ok(())
}

#[test]
fn collapsed_container_hides_descendants_and_lifts_edges() -> TestResult {
    let mut doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "collapse_test", title: "Collapse" }
pages:
  - id: "p1"
    name: "P1"
    topology:
      containers:
        - { id: "vpc", kind: "vpc", label: "VPC" }
        - { id: "sub", kind: "private_subnet", label: "Private Subnet", parent: "vpc" }
      nodes:
        - { id: "ext", label: "External" }
        - { id: "app", label: "App", parent: "sub" }
        - { id: "db", label: "DB", parent: "sub" }
      edges:
        - { id: "e_in", from: "ext", to: "app" }
        - { id: "e_internal", from: "app", to: "db" }
"#,
    )?;
    doc.pages[0].layout_overrides.containers.insert(
        "vpc".to_string(),
        ContainerLayoutOverride {
            collapsed: true,
            ..ContainerLayoutOverride::default()
        },
    );

    let res = layout_page(
        &doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    assert!(res.containers["vpc"].collapsed);
    assert!(res.hidden_ids.contains("sub"));
    assert!(res.hidden_ids.contains("app"));
    assert!(res.hidden_ids.contains("db"));
    assert!(res.hidden_ids.contains("e_internal"));
    assert!(!res.nodes.contains_key("app"));
    assert!(!res.edges.contains_key("e_internal"));
    assert_eq!(res.edges["e_in"].effective_from, "ext");
    assert_eq!(res.edges["e_in"].effective_to, "vpc");
    assert!(res.quality.hard.is_clean());
    Ok(())
}

#[test]
fn pinned_overlap_incomplete_pin_out_of_range_and_layer_visibility_are_handled_honestly(
) -> TestResult {
    let mut doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "edge_overrides", title: "EdgeOverrides" }
pages:
  - id: "p1"
    name: "P1"
    topology:
      nodes:
        - { id: "n1", label: "N1" }
        - { id: "n2", label: "N2" }
        - { id: "n3", label: "N3" }
        - { id: "n4", label: "N4" }
      edges:
        - { id: "e1", from: "n1", to: "n3" }
"#,
    )?;
    // n1 and n2 pinned on top of each other -> overlap preserved & reported honestly
    doc.pages[0].layout_overrides.nodes.insert(
        "n1".to_string(),
        NodeLayoutOverride {
            x: Some(100.0),
            y: Some(100.0),
            pinned: true,
            layer_id: Some("layer_hidden".to_string()),
            ..NodeLayoutOverride::default()
        },
    );
    doc.pages[0].layout_overrides.nodes.insert(
        "n2".to_string(),
        NodeLayoutOverride {
            x: Some(110.0),
            y: Some(100.0),
            pinned: true,
            ..NodeLayoutOverride::default()
        },
    );
    // n3 incomplete pin (missing y)
    doc.pages[0].layout_overrides.nodes.insert(
        "n3".to_string(),
        NodeLayoutOverride {
            x: Some(400.0),
            y: None,
            pinned: true,
            ..NodeLayoutOverride::default()
        },
    );
    // n4 out-of-range coordinate
    doc.pages[0].layout_overrides.nodes.insert(
        "n4".to_string(),
        NodeLayoutOverride {
            x: Some(50_000_000.0),
            y: Some(100.0),
            pinned: true,
            ..NodeLayoutOverride::default()
        },
    );
    // Pinned edge waypoint passing straight through n2
    doc.pages[0].layout_overrides.edges.insert(
        "e1".to_string(),
        EdgeLayoutOverride {
            waypoints: vec![Point2D { x: 130.0, y: 120.0 }],
            ..EdgeLayoutOverride::default()
        },
    );
    doc.pages[0].layout_overrides.layers.push(Layer {
        id: "layer_hidden".to_string(),
        name: "Hidden".to_string(),
        visible: true,
        locked: false,
        color: None,
    });

    let res_visible = layout_page(
        &doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    assert!(res_visible
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_PINNED_OVERLAP));
    assert!(res_visible
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_PIN_INCOMPLETE));
    assert!(res_visible
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_PIN_OUT_OF_RANGE));
    assert!(res_visible
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_PINNED_ROUTE_CROSSES_NODE));
    assert_eq!(res_visible.edges["e1"].origin, RouteOrigin::PinnedWaypoints);
    assert!(res_visible.quality.hard.node_overlaps >= 1);
    assert!(res_visible.quality.hard.edge_node_intersections >= 1);

    // D11: toggling layer visibility must NOT change geometry!
    doc.pages[0].layout_overrides.layers[0].visible = false;
    let res_hidden = layout_page(
        &doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    assert_eq!(res_visible.nodes, res_hidden.nodes);
    assert_eq!(res_visible.edges, res_hidden.edges);
    assert_eq!(res_visible.bounds, res_hidden.bounds);
    Ok(())
}

#[test]
fn pinning_root_node_inside_unpinned_aws_cloud_does_not_shove_container() -> TestResult {
    let mut doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "pin_stability", title: "Pin Stability Guard" }
pages:
  - id: "p1"
    name: "P1"
    topology:
      containers:
        - { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "vpc", kind: "vpc", label: "Main VPC", parent: "aws_cloud" }
      nodes:
        - { id: "floating_s3", label: "Amazon S3" }
        - { id: "app", label: "App Server", parent: "vpc" }
        - { id: "db", label: "Database", parent: "vpc" }
      edges:
        - { id: "e1", from: "floating_s3", to: "app" }
        - { id: "e2", from: "app", to: "db" }
"#,
    )?;

    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();
    let before = layout_page(&doc, "p1", &opts, &measurer, &|| false)?;
    let cloud_before = before.containers["aws_cloud"].outer_rect;
    let vpc_before = before.containers["vpc"].outer_rect;

    // Pin the root-level node strictly inside the unpinned `aws_cloud` bounding box.
    let target_x = f64::from(cloud_before.x + 48);
    let target_y = f64::from(cloud_before.y + 48);
    doc.pages[0].layout_overrides.nodes.insert(
        "floating_s3".to_string(),
        NodeLayoutOverride {
            x: Some(target_x),
            y: Some(target_y),
            pinned: true,
            ..NodeLayoutOverride::default()
        },
    );

    let after = layout_page(&doc, "p1", &opts, &measurer, &|| false)?;
    assert_eq!(
        after.containers["aws_cloud"].outer_rect, cloud_before,
        "unpinned aws_cloud container must NOT be pushed away when a root node is pinned inside it"
    );
    assert_eq!(
        after.containers["vpc"].outer_rect, vpc_before,
        "descendant containers inside unpinned aws_cloud must stay completely stable"
    );
    assert_eq!(after.nodes["floating_s3"].body_rect.x, cloud_before.x + 48);
    assert_eq!(after.nodes["floating_s3"].body_rect.y, cloud_before.y + 48);
    assert!(
        after
            .diagnostics
            .iter()
            .any(|d| d.code == codes::LAYOUT_PINNED_OVERLAP),
        "must emit non-blocking LAYOUT_PINNED_OVERLAP warning: {:?}",
        after.diagnostics
    );
    Ok(())
}
