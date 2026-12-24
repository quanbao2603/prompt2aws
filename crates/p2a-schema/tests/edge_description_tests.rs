use p2a_schema::layout::{EdgeLayoutOverride, Point2D};
use p2a_schema::patch::{
    apply_topology_patch, EdgeChanges, PatchApplyOutcome, TopologyOperation, TopologyPatch,
    CURRENT_PATCH_VERSION,
};
use p2a_schema::{
    check_document_limits, error_codes, fingerprint_full, fingerprint_layout, fingerprint_topology,
    parse_and_validate_json, parse_and_validate_yaml, parse_yaml, to_canonical_json,
    to_canonical_yaml, validate_document, DocumentLimits, Edge, EdgeDirection, SchemaError,
    CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION, MAX_AI_PAGE_DESCRIPTION_BYTES,
    MAX_DOCUMENT_DESCRIPTION_BYTES, MAX_EDGE_DESCRIPTION_BYTES,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const BASELINE_AWS_FIXTURE: &str =
    include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn additive_version_and_limit_constants_match_contract() {
    assert_eq!(CURRENT_SCHEMA_VERSION, 1);
    assert_eq!(CURRENT_SPEC_REVISION, "1.2");
    assert_eq!(CURRENT_PATCH_VERSION, 1);
    assert_eq!(MAX_EDGE_DESCRIPTION_BYTES, 16 * 1024);
    assert_eq!(MAX_AI_PAGE_DESCRIPTION_BYTES, 256 * 1024);
    assert_eq!(MAX_DOCUMENT_DESCRIPTION_BYTES, 1024 * 1024);
}

#[test]
fn legacy_and_current_docs_without_description_keep_identical_fingerprints() -> TestResult {
    let (golden_doc, report) = parse_and_validate_yaml(BASELINE_AWS_FIXTURE)?;
    assert!(!report.has_errors());
    assert!(golden_doc.pages[0]
        .topology
        .edges
        .iter()
        .all(|e| e.description.is_none()));
    let canonical_json = to_canonical_json(&golden_doc)?;
    assert!(!canonical_json.contains("\"description\": null"));
    let (from_json, _) = parse_and_validate_json(&canonical_json)?;
    assert_eq!(
        fingerprint_topology(&golden_doc)?,
        fingerprint_topology(&from_json)?
    );
    assert_eq!(
        fingerprint_full(&golden_doc)?,
        fingerprint_full(&from_json)?
    );
    assert_eq!(
        fingerprint_layout(&golden_doc)?,
        fingerprint_layout(&from_json)?
    );

    let yaml_1_0 = r#"
schema_version: 1
spec_revision: "1.0"
meta: { id: "compat_doc", title: "Compat" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - { id: "n1", kind: "service", label: "A" }
        - { id: "n2", kind: "service", label: "B" }
      edges:
        - { id: "e1", from: "n1", to: "n2", label: "Call" }
"#;
    let yaml_1_1 = yaml_1_0.replace("\"1.0\"", "\"1.1\"");
    let yaml_1_2 = yaml_1_0.replace("\"1.0\"", "\"1.2\"");

    let doc_1_0 = parse_yaml(yaml_1_0)?;
    let doc_1_1 = parse_yaml(&yaml_1_1)?;
    let doc_1_2 = parse_yaml(&yaml_1_2)?;
    let json_1_2 = to_canonical_json(&doc_1_2)?;
    let (doc_json, _) = parse_and_validate_json(&json_1_2)?;

    let fp_topo = fingerprint_topology(&doc_1_2)?;
    let fp_full = fingerprint_full(&doc_1_2)?;
    let fp_layout = fingerprint_layout(&doc_1_2)?;

    assert_eq!(fingerprint_topology(&doc_1_0)?, fp_topo);
    assert_eq!(fingerprint_topology(&doc_1_1)?, fp_topo);
    assert_eq!(fingerprint_topology(&doc_json)?, fp_topo);
    assert_eq!(fingerprint_full(&doc_1_0)?, fp_full);
    assert_eq!(fingerprint_full(&doc_1_1)?, fp_full);
    assert_eq!(fingerprint_full(&doc_json)?, fp_full);
    assert_eq!(fingerprint_layout(&doc_1_0)?, fp_layout);
    assert_eq!(fingerprint_layout(&doc_1_1)?, fp_layout);
    assert_eq!(fingerprint_layout(&doc_json)?, fp_layout);
    assert!(!to_canonical_yaml(&doc_1_2)?.contains("description:"));
    Ok(())
}

#[test]
fn edge_changes_description_omitted_set_clear_and_preserves_layout_overrides() -> TestResult {
    let mut doc = parse_yaml(
        r#"
schema_version: 1
spec_revision: "1.2"
meta: { id: "edge_desc_patch", title: "Edge Desc Patch" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - { id: "lambda", kind: "service", label: "Lambda" }
        - { id: "ssm", kind: "service", label: "SSM" }
        - { id: "cw", kind: "service", label: "CloudWatch" }
      edges:
        - id: "e_ssm"
          from: "lambda"
          to: "ssm"
          label: "GetParameter"
"#,
    )?;
    doc.pages[0].layout_overrides.edges.insert(
        "e_ssm".to_string(),
        EdgeLayoutOverride {
            waypoints: vec![Point2D { x: 160.0, y: 120.0 }],
            color: Some("#0073bb".to_string()),
            ..Default::default()
        },
    );

    let fp_topo_0 = fingerprint_topology(&doc)?;
    let fp_full_0 = fingerprint_full(&doc)?;
    let fp_layout_0 = fingerprint_layout(&doc)?;

    // 1. Set description + AddEdge with description
    let patch_set: TopologyPatch = serde_json::from_value(serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": fp_topo_0,
        "summary": "Set description on e_ssm and add e_cw with description",
        "source": { "actor": "ai", "request_id": "req-1" },
        "operations": [
            {
                "op": "update_edge",
                "id": "e_ssm",
                "changes": { "description": "Fetch SecureString with WithDecryption=true" }
            },
            {
                "op": "add_edge",
                "edge": {
                    "id": "e_cw",
                    "from": "lambda",
                    "to": "cw",
                    "label": "FilterLogEvents",
                    "description": "Reads bounded incident logs from /aws/lambda/demo"
                }
            }
        ]
    }))?;

    doc = match apply_topology_patch(&doc, &patch_set)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };

    assert_eq!(
        doc.pages[0].topology.edges[0].description.as_deref(),
        Some("Fetch SecureString with WithDecryption=true")
    );
    assert_eq!(
        doc.pages[0].topology.edges[1].description.as_deref(),
        Some("Reads bounded incident logs from /aws/lambda/demo")
    );
    // Layout overrides and layout fingerprint MUST be untouched!
    assert_eq!(fingerprint_layout(&doc)?, fp_layout_0);
    assert!(doc.pages[0].layout_overrides.edges.contains_key("e_ssm"));
    assert_ne!(fingerprint_topology(&doc)?, fp_topo_0);
    assert_ne!(fingerprint_full(&doc)?, fp_full_0);

    // 2. Omitted description preserves existing description
    let fp_topo_1 = fingerprint_topology(&doc)?;
    let patch_omit: TopologyPatch = serde_json::from_value(serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": fp_topo_1,
        "summary": "Update label only, omitting description",
        "source": { "actor": "user", "request_id": "req-2" },
        "operations": [
            {
                "op": "update_edge",
                "id": "e_ssm",
                "changes": { "label": "SSM GetParameter" }
            }
        ]
    }))?;
    doc = match apply_topology_patch(&doc, &patch_omit)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };
    assert_eq!(
        doc.pages[0].topology.edges[0].description.as_deref(),
        Some("Fetch SecureString with WithDecryption=true")
    );
    assert_eq!(fingerprint_layout(&doc)?, fp_layout_0);
    assert!(doc.pages[0].layout_overrides.edges.contains_key("e_ssm"));

    // 3. JSON null clears description to None and still preserves layout_overrides
    let fp_topo_2 = fingerprint_topology(&doc)?;
    let patch_clear: TopologyPatch = serde_json::from_value(serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": fp_topo_2,
        "summary": "Clear edge description with JSON null",
        "source": { "actor": "user", "request_id": "req-3" },
        "operations": [
            {
                "op": "update_edge",
                "id": "e_ssm",
                "changes": { "description": null }
            }
        ]
    }))?;
    doc = match apply_topology_patch(&doc, &patch_clear)? {
        PatchApplyOutcome::Applied { document, .. } => *document,
        PatchApplyOutcome::Conflict { conflict } => {
            return Err(format!("unexpected conflict: {}", conflict.message).into());
        }
    };
    assert_eq!(doc.pages[0].topology.edges[0].description, None);
    assert_eq!(fingerprint_layout(&doc)?, fp_layout_0);
    assert!(doc.pages[0].layout_overrides.edges.contains_key("e_ssm"));
    assert_ne!(fingerprint_topology(&doc)?, fp_topo_2);

    Ok(())
}

#[test]
fn edge_description_exceeding_16_kib_utf8_triggers_error_code_across_paths() -> TestResult {
    let base_doc = parse_yaml(
        r#"
schema_version: 1
spec_revision: "1.2"
meta: { id: "desc_limit", title: "Desc Limit" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - { id: "n1", kind: "service", label: "A" }
        - { id: "n2", kind: "service", label: "B" }
      edges:
        - { id: "e1", from: "n1", to: "n2", label: "Call" }
"#,
    )?;

    // Exact 16 KiB UTF-8 (multi-byte UTF-8 boundary: 4096 * 4-byte emoji = 16384 bytes) passes!
    let exact_16k = "\u{1F600}".repeat(4096);
    assert_eq!(exact_16k.len(), MAX_EDGE_DESCRIPTION_BYTES);
    let fp = fingerprint_topology(&base_doc)?;
    let exact_patch = TopologyPatch {
        patch_kind: "topology".to_string(),
        patch_version: 1,
        document_revision: Some(base_doc.document_revision),
        target_page_id: "page_main".to_string(),
        base_topology_fingerprint: fp.clone(),
        base_full_fingerprint: None,
        summary: "Exact 16 KiB UTF-8 description".to_string(),
        source: p2a_schema::patch::PatchSource {
            actor: p2a_schema::patch::PatchActor::User,
            provider: None,
            request_id: "ok-16k".to_string(),
        },
        operations: vec![TopologyOperation::UpdateEdge {
            id: "e1".to_string(),
            changes: EdgeChanges {
                description: Some(Some(exact_16k)),
                ..Default::default()
            },
        }],
    };
    assert!(matches!(
        apply_topology_patch(&base_doc, &exact_patch)?,
        PatchApplyOutcome::Applied { .. }
    ));

    // 16 KiB + 1 byte fails in apply_topology_patch, validate_document, check_document_limits, and parse_yaml
    let too_large = "a".repeat(MAX_EDGE_DESCRIPTION_BYTES + 1);
    let oversized_update_patch = TopologyPatch {
        operations: vec![TopologyOperation::UpdateEdge {
            id: "e1".to_string(),
            changes: EdgeChanges {
                description: Some(Some(too_large.clone())),
                ..Default::default()
            },
        }],
        ..exact_patch.clone()
    };
    let err = apply_topology_patch(&base_doc, &oversized_update_patch);
    assert!(matches!(
        err,
        Err(SchemaError::ValidationFailed { ref report })
            if report.errors().any(|i| i.code == error_codes::EDGE_DESCRIPTION_TOO_LARGE)
    ));

    let oversized_add_patch = TopologyPatch {
        operations: vec![TopologyOperation::AddEdge {
            edge: Edge {
                id: "e2".to_string(),
                from: "n1".to_string(),
                to: "n2".to_string(),
                label: Some("Oversized".to_string()),
                description: Some(too_large.clone()),
                direction: EdgeDirection::OneWay,
                relation: None,
                style: None,
                iac_dependency: None,
                simulation_action: None,
            },
        }],
        ..exact_patch
    };
    assert!(matches!(
        apply_topology_patch(&base_doc, &oversized_add_patch),
        Err(SchemaError::ValidationFailed { ref report })
            if report.errors().any(|i| i.code == error_codes::EDGE_DESCRIPTION_TOO_LARGE)
    ));

    let mut invalid_doc = base_doc;
    invalid_doc.pages[0].topology.edges[0].description = Some(too_large.clone());
    let report = validate_document(&invalid_doc);
    assert!(report
        .errors()
        .any(|i| i.code == error_codes::EDGE_DESCRIPTION_TOO_LARGE));
    assert!(matches!(
        check_document_limits(&invalid_doc, DocumentLimits::default()),
        Err(SchemaError::ValidationFailed { ref report })
            if report.errors().any(|i| i.code == error_codes::EDGE_DESCRIPTION_TOO_LARGE)
    ));

    let oversized_yaml = to_canonical_yaml(&invalid_doc)?;
    assert!(matches!(
        parse_yaml(&oversized_yaml),
        Err(SchemaError::ValidationFailed { ref report })
            if report.errors().any(|i| i.code == error_codes::EDGE_DESCRIPTION_TOO_LARGE)
    ));
    Ok(())
}

#[test]
fn total_edge_descriptions_exceeding_1_mib_triggers_document_limit_exceeded() -> TestResult {
    let mut doc = parse_yaml(
        r#"
schema_version: 1
spec_revision: "1.2"
meta: { id: "doc_desc_limit", title: "Doc Desc Limit" }
pages:
  - id: "page_main"
    name: "Main"
    topology:
      nodes:
        - { id: "n1", kind: "service", label: "A" }
        - { id: "n2", kind: "service", label: "B" }
      edges: []
"#,
    )?;

    // 65 edges * 16 KiB = 1,064,960 bytes > 1 MiB (each edge <= 16 KiB individually)
    let chunk_16k = "x".repeat(MAX_EDGE_DESCRIPTION_BYTES);
    for idx in 0..65 {
        doc.pages[0].topology.edges.push(Edge {
            id: format!("e_{idx}"),
            from: "n1".to_string(),
            to: "n2".to_string(),
            label: None,
            description: Some(chunk_16k.clone()),
            direction: EdgeDirection::OneWay,
            relation: None,
            style: None,
            iac_dependency: None,
            simulation_action: None,
        });
    }

    let report = validate_document(&doc);
    assert!(report
        .errors()
        .any(|i| i.code == error_codes::DOCUMENT_LIMIT_EXCEEDED));
    assert!(!report
        .errors()
        .any(|i| i.code == error_codes::EDGE_DESCRIPTION_TOO_LARGE));
    assert!(matches!(
        check_document_limits(&doc, DocumentLimits::default()),
        Err(SchemaError::ValidationFailed { ref report })
            if report.errors().any(|i| i.code == error_codes::DOCUMENT_LIMIT_EXCEEDED)
    ));
    Ok(())
}
