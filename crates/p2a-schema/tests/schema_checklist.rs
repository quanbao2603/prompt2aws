use std::collections::BTreeMap;
use std::path::PathBuf;

use p2a_schema::catalog::{CuratedRulesDocument, GeneratedCatalog};
use p2a_schema::json_schema::{
    document_json_schema, schema_to_pretty_json, topology_patch_json_schema,
};
use p2a_schema::layout::{ContainerLayoutOverride, Point2D, PortAnchor, PortSide};
use p2a_schema::model::FlowDirection;
use p2a_schema::patch::{
    apply_layout_patch, apply_topology_patch, ConflictKind, LayoutOperation, LayoutPatch,
    NodeChanges, PatchActor, PatchApplyOutcome, PatchSource, Size2D, TopologyOperation,
    TopologyPatch,
};
use p2a_schema::wire::{build_ai_wire_request, parse_ai_wire_response, AiSelection};
use p2a_schema::{
    error_codes, fingerprint_full, fingerprint_layout, fingerprint_topology,
    parse_and_validate_json, parse_and_validate_yaml, parse_yaml, to_canonical_json,
    to_canonical_yaml, validate_document, CatalogEntryKind, CatalogRef, Edge, EdgeDirection,
    EdgeRelation, Node, NodeKind, SchemaError,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn workspace_fixture(rel_path: &str) -> Result<String, Box<dyn std::error::Error>> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = manifest_dir
        .join("..")
        .join("..")
        .join("fixtures")
        .join(rel_path);
    Ok(std::fs::read_to_string(path)?)
}

#[test]
fn golden_aws_4_level_fixture_parses_validates_and_round_trips_yaml_json() -> TestResult {
    let yaml = workspace_fixture("schema/aws-workload-discovery.p2a.yaml")?;
    let (doc, report) = parse_and_validate_yaml(&yaml)?;
    assert!(!report.has_errors());
    assert_eq!(doc.pages.len(), 1);
    assert_eq!(doc.pages[0].topology.containers.len(), 9);
    assert_eq!(doc.pages[0].topology.nodes.len(), 27);
    assert_eq!(doc.pages[0].topology.edges.len(), 27);

    // YAML -> JSON -> YAML deterministic round-trip
    let canonical_json = to_canonical_json(&doc)?;
    let (from_json, json_report) = parse_and_validate_json(&canonical_json)?;
    assert!(!json_report.has_errors());

    let canonical_yaml_a = to_canonical_yaml(&doc)?;
    let canonical_yaml_b = to_canonical_yaml(&from_json)?;
    assert_eq!(canonical_yaml_a, canonical_yaml_b);

    assert_eq!(
        fingerprint_topology(&doc)?,
        fingerprint_topology(&from_json)?
    );
    assert_eq!(fingerprint_full(&doc)?, fingerprint_full(&from_json)?);
    Ok(())
}

#[test]
fn golden_logical_architecture_without_aws_catalog_ref_is_valid() -> TestResult {
    let yaml = workspace_fixture("schema/logical-architecture.p2a.yaml")?;
    let (doc, report) = parse_and_validate_yaml(&yaml)?;
    assert!(!report.has_errors());
    assert!(doc.pages[0]
        .topology
        .nodes
        .iter()
        .all(|n| n.catalog_ref.is_none()));
    assert_eq!(doc.pages[0].topology.annotations.len(), 1);
    Ok(())
}

#[test]
fn shorthand_single_page_migrates_to_canonical_page_main() -> TestResult {
    let yaml = workspace_fixture("schema/shorthand-single-page.p2a.yaml")?;
    let (doc, report) = parse_and_validate_yaml(&yaml)?;
    assert!(!report.has_errors());
    assert_eq!(doc.pages.len(), 1);
    assert_eq!(doc.pages[0].id, "page_main");
    assert_eq!(doc.pages[0].topology.nodes.len(), 2);
    Ok(())
}

#[test]
fn rejects_future_and_zero_schema_version() {
    let future_yaml = r#"
schema_version: 99
meta:
  id: "future_doc"
  title: "Future"
pages: []
"#;
    let err = parse_yaml(future_yaml);
    assert!(matches!(
        err,
        Err(SchemaError::UnsupportedFutureVersion { found: 99, .. })
    ));

    let zero_yaml = r#"
schema_version: 0
meta:
  id: "zero_doc"
  title: "Zero"
pages: []
"#;
    let err_zero = parse_yaml(zero_yaml);
    assert!(matches!(
        err_zero,
        Err(SchemaError::InvalidSchemaVersion { found: 0, .. })
    ));
}

#[test]
fn rejects_duplicate_ids_missing_endpoints_and_container_cycles() -> TestResult {
    let invalid_yaml = r#"
schema_version: 1
meta:
  id: "broken_doc"
  title: "Broken"
pages:
  - id: "page_main"
    name: "Broken"
    topology:
      containers:
        - { id: "c_a", kind: "vpc", label: "A", parent: "c_b" }
        - { id: "c_b", kind: "vpc", label: "B", parent: "c_a" }
      nodes:
        - { id: "dup_id", kind: "service", label: "One" }
        - { id: "dup_id", kind: "service", label: "Two" }
      edges:
        - { id: "e_bad", from: "dup_id", to: "does_not_exist" }
"#;
    let doc = parse_yaml(invalid_yaml)?;
    let report = validate_document(&doc);
    assert!(report.has_errors());
    let codes: Vec<&str> = report.errors().map(|e| e.code.as_str()).collect();
    assert!(codes.contains(&error_codes::CONTAINER_CYCLE));
    assert!(codes.contains(&error_codes::DUPLICATE_ID));
    assert!(codes.contains(&error_codes::MISSING_EDGE_ENDPOINT));
    Ok(())
}

#[test]
fn rejects_secrets_and_runtime_metrics_in_document() -> TestResult {
    let dirty_yaml = r#"
schema_version: 1
meta:
  id: "dirty_doc"
  title: "Dirty"
pages:
  - id: "page_main"
    name: "Dirty"
    topology:
      nodes:
        - id: "api"
          kind: "service"
          label: "API"
          metadata:
            api_key: "sk-should-never-be-stored"
            request_count: 42
extensions:
  invalid_namespace: {}
"#;
    let doc = parse_yaml(dirty_yaml)?;
    let report = validate_document(&doc);
    let codes: Vec<&str> = report.errors().map(|e| e.code.as_str()).collect();
    assert!(codes.contains(&error_codes::FORBIDDEN_SECRET_FIELD));
    assert!(codes.contains(&error_codes::FORBIDDEN_RUNTIME_METRIC_FIELD));
    assert!(codes.contains(&error_codes::INVALID_EXTENSION_NAMESPACE));
    Ok(())
}

#[test]
fn topology_patch_preserves_layout_overrides_and_layout_patch_does_not_mutate_topology(
) -> TestResult {
    let yaml = workspace_fixture("schema/aws-workload-discovery.p2a.yaml")?;
    let (doc, _) = parse_and_validate_yaml(&yaml)?;
    let initial_topo_fp = fingerprint_topology(&doc)?;
    let initial_full_fp = fingerprint_full(&doc)?;

    // 1. User pins `appsync` on canvas via LayoutPatch
    let layout_patch = LayoutPatch {
        patch_kind: "layout".to_string(),
        patch_version: 1,
        document_revision: Some(doc.document_revision),
        target_page_id: "page_main".to_string(),
        base_full_fingerprint: initial_full_fp,
        source: PatchSource {
            actor: PatchActor::Canvas,
            provider: None,
            request_id: "drag_1".to_string(),
        },
        operations: vec![
            LayoutOperation::PinNode {
                id: "appsync".to_string(),
                position: Point2D { x: 420.0, y: 310.0 },
                size: Some(Size2D { w: 72.0, h: 72.0 }),
                label_position: None,
                layer_id: None,
            },
            LayoutOperation::SetEdgeRoute {
                id: "e05".to_string(),
                source_port: Some(PortAnchor {
                    side: PortSide::Right,
                    offset: 0.5,
                }),
                target_port: Some(PortAnchor {
                    side: PortSide::Left,
                    offset: 0.5,
                }),
                waypoints: vec![Point2D { x: 350.0, y: 310.0 }],
                label_offset: None,
                color: None,
                routing_style: None,
                clear_routing_style: false,
            },
        ],
    };

    let after_layout = match apply_layout_patch(&doc, &layout_patch)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected layout conflict: {}", conflict.message).into());
        }
    };

    // LayoutPatch must NOT change topology fingerprint!
    assert_eq!(fingerprint_topology(&after_layout)?, initial_topo_fp);
    assert_ne!(
        fingerprint_layout(&after_layout)?,
        fingerprint_layout(&doc)?
    );

    // 2. AI submits a TopologyPatch based on `initial_topo_fp` (while user dragged `appsync`!)
    let topo_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(doc.document_revision),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: initial_topo_fp,
        base_full_fingerprint: None,
        summary: "Add ElastiCache Redis in Data component".to_string(),
        source: PatchSource {
            actor: PatchActor::Ai,
            provider: Some("ollama".to_string()),
            request_id: "ai_req_1".to_string(),
        },
        operations: vec![
            TopologyOperation::AddNode {
                node: Node {
                    id: "redis_cache".to_string(),
                    kind: NodeKind::Service,
                    label: "Amazon ElastiCache".to_string(),
                    subtitle: Some("Redis Cache".to_string()),
                    parent: Some("data_comp".to_string()),
                    catalog_ref: Some(CatalogRef {
                        catalog_id: "aws-icons".to_string(),
                        entry_id: "service:databases:amazon-elasticache".to_string(),
                        kind: CatalogEntryKind::Service,
                        category: Some("databases".to_string()),
                        slug: "amazon-elasticache".to_string(),
                        asset: Some("icons/services/databases/amazon-elasticache.svg".to_string()),
                        service_entry_id: None,
                        aliases: vec!["redis".to_string()],
                        catalog_content_hash: None,
                    }),
                    icon_ref: None,
                    metadata: BTreeMap::new(),
                    iac: None,
                    pricing: None,
                    simulation: None,
                    aws_ref: None,
                    custom_data: BTreeMap::new(),
                },
            },
            TopologyOperation::AddEdge {
                edge: Edge {
                    id: "e_gremlin_redis".to_string(),
                    from: "lambda_gremlin".to_string(),
                    to: "redis_cache".to_string(),
                    label: None,
                    description: None,
                    direction: EdgeDirection::Bidirectional,
                    relation: Some(EdgeRelation::DataRead),
                    style: None,
                    iac_dependency: None,
                    simulation_action: None,
                },
            },
            TopologyOperation::UpdateNode {
                id: "neptune".to_string(),
                changes: NodeChanges {
                    subtitle: Some(Some("Primary Graph DB".to_string())),
                    ..NodeChanges::default()
                },
            },
        ],
    };

    let after_topo = match apply_topology_patch(&after_layout, &topo_patch)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected topology conflict: {}", conflict.message).into());
        }
    };

    // Pinned `appsync` override MUST remain completely preserved!
    let pinned_appsync = after_topo.pages[0].layout_overrides.nodes.get("appsync");
    assert!(pinned_appsync.is_some());
    if let Some(ov) = pinned_appsync {
        assert_eq!(ov.x, Some(420.0));
        assert_eq!(ov.y, Some(310.0));
        assert!(ov.pinned);
    }
    assert!(after_topo.pages[0]
        .topology
        .nodes
        .iter()
        .any(|n| n.id == "redis_cache"));

    // 3. Stale topology patch must be blocked by Edit Gate
    let stale_outcome = apply_topology_patch(&after_topo, &topo_patch)?;
    assert!(matches!(
        stale_outcome,
        PatchApplyOutcome::Conflict {
            conflict
        } if conflict.kind == ConflictKind::TopologyStale
    ));

    // 4. Destructive delete without cascade=true must return RequiresApproval
    let delete_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(after_topo.document_revision),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: fingerprint_topology(&after_topo)?,
        base_full_fingerprint: None,
        summary: "Attempt non-cascade delete of VPC".to_string(),
        source: PatchSource {
            actor: PatchActor::McpAgent("cursor".to_string()),
            provider: None,
            request_id: "mcp_del_1".to_string(),
        },
        operations: vec![TopologyOperation::DeleteContainer {
            id: "vpc_main".to_string(),
            cascade: false,
        }],
    };
    let approval_outcome = apply_topology_patch(&after_topo, &delete_patch)?;
    assert!(matches!(
        approval_outcome,
        PatchApplyOutcome::Conflict {
            conflict
        } if conflict.kind == ConflictKind::RequiresApproval && !conflict.affected_ids.is_empty()
    ));

    Ok(())
}

#[test]
fn container_direction_is_layout_only_and_round_trips_as_revision_1_2() -> TestResult {
    let mut doc = parse_yaml(
        r#"
 schema_version: 1
 spec_revision: "1.1"
 meta:
   id: "direction_test"
   title: "Direction"
 pages:
   - id: "page_main"
     name: "Main"
     direction: "LR"
     topology:
       containers:
         - { id: "group", kind: "component_group", label: "Group" }
       nodes: []
       edges: []
     layout_overrides:
       containers:
         group:
           pinned: false
 "#,
    )?;

    let topology_before = fingerprint_topology(&doc)?;
    doc.pages[0].layout_overrides.containers.insert(
        "group".to_string(),
        ContainerLayoutOverride {
            direction: Some(FlowDirection::Tb),
            ..ContainerLayoutOverride::default()
        },
    );
    assert_eq!(fingerprint_topology(&doc)?, topology_before);
    assert_ne!(
        fingerprint_layout(&doc)?,
        fingerprint_layout(&parse_yaml(
            r#"
 schema_version: 1
 meta: { id: "direction_test", title: "Direction" }
 pages:
   - id: "page_main"
     name: "Main"
     topology:
       containers: [{ id: "group", kind: "component_group", label: "Group" }]
 "#,
        )?)?
    );

    let rendered = to_canonical_yaml(&doc)?;
    let reparsed = parse_yaml(&rendered)?;
    assert_eq!(reparsed.spec_revision, "1.1");
    assert_eq!(
        reparsed.pages[0]
            .layout_overrides
            .containers
            .get("group")
            .and_then(|ov| ov.direction),
        Some(FlowDirection::Tb)
    );
    assert!(rendered.contains("direction: TB"));
    assert_eq!(fingerprint_full(&reparsed)?, fingerprint_full(&doc)?);
    let schema_json = schema_to_pretty_json(&document_json_schema())?;
    assert!(schema_json.contains("\"ContainerLayoutOverride\""));
    assert!(schema_json.contains("\"direction\""));
    Ok(())
}

#[test]
fn fingerprint_is_invariant_to_entity_order_and_serialization_noise() -> TestResult {
    let yaml_a = r#"
schema_version: 1
meta:
  id: "fp_test"
  title: "FP"
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - { id: "node_b", kind: "service", label: "B" }
        - { id: "node_a", kind: "service", label: "A" }
      edges:
        - { id: "e_1", from: "node_a", to: "node_b" }
"#;
    let json_b = r#"{
  "schema_version": 1,
  "meta": { "title": "FP", "id": "fp_test" },
  "pages": [{
    "name": "Main",
    "id": "page_main",
    "topology": {
      "edges": [{ "to": "node_b", "from": "node_a", "id": "e_1" }],
      "nodes": [
        { "label": "A", "kind": "service", "id": "node_a" },
        { "label": "B", "kind": "service", "id": "node_b" }
      ]
    }
  }]
}"#;

    let (doc_a, _) = parse_and_validate_yaml(yaml_a)?;
    let (doc_b, _) = parse_and_validate_json(json_b)?;
    assert_eq!(fingerprint_topology(&doc_a)?, fingerprint_topology(&doc_b)?);
    assert_eq!(fingerprint_full(&doc_a)?, fingerprint_full(&doc_b)?);
    Ok(())
}

#[test]
fn drawio_plain_and_compressed_fixtures_preserve_opaque_data_with_warnings() -> TestResult {
    let plain_yaml = workspace_fixture("schema/drawio-plain-opaque.p2a.yaml")?;
    let (plain_doc, plain_report) = parse_and_validate_yaml(&plain_yaml)?;
    assert!(!plain_report.has_errors());
    assert!(plain_report
        .warnings()
        .any(|w| w.code == error_codes::OPAQUE_PROJECTION_PRESERVED));

    let round_tripped_yaml = to_canonical_yaml(&plain_doc)?;
    let (plain_again, _) = parse_and_validate_yaml(&round_tripped_yaml)?;
    assert_eq!(
        plain_doc.pages[0].projections,
        plain_again.pages[0].projections
    );

    let comp_yaml = workspace_fixture("schema/drawio-compressed-unsupported.p2a.yaml")?;
    let (comp_doc, comp_report) = parse_and_validate_yaml(&comp_yaml)?;
    assert!(!comp_report.has_errors());
    assert!(comp_report
        .warnings()
        .any(|w| w.code == error_codes::OPAQUE_PAGE_UNPARSED));
    assert!(comp_doc.pages[0].projections.drawio.is_some());
    Ok(())
}

#[test]
fn catalog_generated_and_curated_fixtures_stay_separated_and_keep_unmapped_resources() -> TestResult
{
    let gen_json = workspace_fixture("catalog/catalog.generated.sample.json")?;
    let generated: GeneratedCatalog = serde_json::from_str(&gen_json)?;
    assert_eq!(generated.schema_version, 2);
    assert!(generated
        .icons
        .iter()
        .any(|i| i.id == "resource:general-icons:container-image" && i.service_entry_id.is_none()));

    let curated_yaml = workspace_fixture("catalog/rules.curated.sample.yaml")?;
    let curated: CuratedRulesDocument = serde_yaml_ng::from_str(&curated_yaml)?;
    assert_eq!(curated.schema_version, 1);
    assert!(curated.services.contains_key("service:compute:aws-lambda"));
    if let Some(lambda_rule) = curated.services.get("service:compute:aws-lambda") {
        // Backward compatibility: older fixtures without contextual/forbidden fields parse cleanly
        assert!(lambda_rule.contextual_parent_kinds.is_empty());
        assert!(lambda_rule.forbidden_parent_kinds.is_empty());
    }
    assert_eq!(
        curated.aliases.get("s3").map(String::as_str),
        Some("service:storage:amazon-simple-storage-service")
    );
    Ok(())
}

#[test]
fn ai_wire_request_strips_layout_and_response_rejects_coordinates_and_xml() -> TestResult {
    let yaml = workspace_fixture("schema/aws-workload-discovery.p2a.yaml")?;
    let (doc, _) = parse_and_validate_yaml(&yaml)?;
    let wire_req = build_ai_wire_request(
        &doc,
        "page_main",
        "req_wire_1",
        AiSelection {
            node_ids: vec!["appsync".to_string()],
            ..AiSelection::default()
        },
        Vec::new(),
        Vec::new(),
    )?;
    let wire_json = serde_json::to_string(&wire_req)?;
    assert!(!wire_json.contains("layout_overrides"));
    assert!(!wire_json.contains("projections"));

    let xml_resp = r#"<mxCell id="2" value="Bad" x="10" y="20"/>"#;
    assert!(parse_ai_wire_response(xml_resp).is_err());

    let coords_resp = r#"{
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": "sha256:abc",
        "summary": "Bad coordinates",
        "source": { "actor": "ai", "request_id": "r1" },
        "operations": [{ "op": "add_node", "node": { "id": "n1", "label": "X", "x": 100 } }]
    }"#;
    assert!(parse_ai_wire_response(coords_resp).is_err());
    Ok(())
}

#[test]
fn generates_valid_json_schemas_from_rust_contract() -> TestResult {
    let doc_schema = schema_to_pretty_json(&document_json_schema())?;
    assert!(doc_schema.contains("ArchitectureDocument"));
    assert!(doc_schema.contains("layout_overrides"));

    let patch_schema = schema_to_pretty_json(&topology_patch_json_schema())?;
    assert!(patch_schema.contains("TopologyPatch"));
    Ok(())
}

#[test]
fn json_null_clears_optional_subtitle_and_parent_while_omitted_fields_stay_intact() -> TestResult {
    let mut doc = parse_yaml(
        r#"
schema_version: 1
spec_revision: "1.2"
meta:
  id: "null_clear_test"
  title: "Null Clear Test"
pages:
  - id: "page_main"
    name: "Main"
    topology:
      containers:
        - id: "aws_cloud_1"
          kind: "aws_cloud"
          label: "AWS Cloud"
          subtitle: "eqweweww"
      nodes:
        - id: "fn_1"
          kind: "aws_service"
          label: "Lambda"
          subtitle: "old-sub"
          parent: "aws_cloud_1"
      edges: []
"#,
    )?;
    let fp = fingerprint_topology(&doc)?;
    let patch_json = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": fp,
        "summary": "Clear container subtitle and node parent via JSON null",
        "source": { "actor": "canvas", "request_id": "clear-1" },
        "operations": [
            {
                "op": "update_container",
                "id": "aws_cloud_1",
                "changes": { "label": "AWS Cloud", "subtitle": null }
            },
            {
                "op": "update_node",
                "id": "fn_1",
                "changes": { "parent": null }
            }
        ]
    });
    let patch: TopologyPatch = serde_json::from_value(patch_json)?;
    doc = match apply_topology_patch(&doc, &patch)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };
    assert_eq!(doc.pages[0].topology.containers[0].subtitle, None);
    assert_eq!(doc.pages[0].topology.nodes[0].parent, None);
    // Omitted `subtitle` on fn_1 must remain untouched!
    assert_eq!(
        doc.pages[0].topology.nodes[0].subtitle.as_deref(),
        Some("old-sub")
    );
    Ok(())
}
