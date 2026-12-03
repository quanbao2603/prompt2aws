use p2a_schema::{
    error_codes, parse_yaml_with_limits, parse_yaml_with_report, to_canonical_yaml, DocumentLimits,
    SchemaError, CURRENT_SPEC_REVISION,
};

#[test]
fn spec_1_1_migrates_idempotently_to_1_2_and_preserves_extensions_and_opaque(
) -> Result<(), Box<dyn std::error::Error>> {
    let yaml_1_1 = r#"
schema_version: 1
spec_revision: "1.1"
document_revision: 3
meta:
  id: doc_mig
  title: Migration Fixture
pages:
  - id: page_main
    name: Main
    topology:
      containers: []
      nodes:
        - id: api
          label: API Gateway
      edges: []
    projections:
      drawio:
        format: mxfile
        projection_schema_version: 1
        compression: plain_xml
        opaque_pages:
          - page_id: page_extra
            raw_payload: "<mxGraphModel><root/></mxGraphModel>"
            encoding: plain_xml
            reason: unsupported_custom_page
extensions:
  x-team:
    owner: platform
"#;

    let (doc1, report1) = parse_yaml_with_report(yaml_1_1)?;
    assert!(report1.migrated);
    assert_eq!(report1.source_spec_revision, "1.1");
    assert_eq!(report1.target_spec_revision, CURRENT_SPEC_REVISION);
    assert_eq!(report1.preserved_extensions, 1);
    assert_eq!(report1.preserved_opaque_pages, 1);
    assert_eq!(doc1.spec_revision, CURRENT_SPEC_REVISION);

    // Re-parsing canonicalized 1.2 output must be idempotent (migrated == false).
    let canonical = to_canonical_yaml(&doc1)?;
    let (doc2, report2) = parse_yaml_with_report(&canonical)?;
    assert!(!report2.migrated);
    assert_eq!(doc1, doc2);
    Ok(())
}

#[test]
fn future_spec_revision_and_future_schema_version_are_rejected() {
    let future_spec = r#"
schema_version: 1
spec_revision: "2.0"
meta:
  id: future_doc
  title: Future Spec
pages: []
"#;
    let res = parse_yaml_with_report(future_spec);
    assert!(matches!(
        res,
        Err(SchemaError::ValidationFailed { ref report })
            if report
                .issues
                .iter()
                .any(|i| i.code == error_codes::UNSUPPORTED_FUTURE_SPEC_REVISION)
    ));

    let future_schema = r#"
schema_version: 99
spec_revision: "1.2"
meta:
  id: future_schema
  title: Future Schema
pages: []
"#;
    assert!(matches!(
        parse_yaml_with_report(future_schema),
        Err(SchemaError::UnsupportedFutureVersion { found: 99, .. })
    ));
}

#[test]
fn document_limits_block_oversized_payload_and_excessive_nesting_depth() {
    let tiny_limits = DocumentLimits {
        max_bytes: 32,
        ..Default::default()
    };
    let payload =
        "schema_version: 1\nspec_revision: \"1.2\"\nmeta:\n  id: a\n  title: b\npages: []\n";
    let res = parse_yaml_with_limits(payload, tiny_limits);
    assert!(matches!(
        res,
        Err(SchemaError::ValidationFailed { ref report })
            if report
                .issues
                .iter()
                .any(|i| i.code == error_codes::DOCUMENT_LIMIT_EXCEEDED)
    ));

    let deep_yaml = r#"
schema_version: 1
spec_revision: "1.2"
meta:
  id: deep_doc
  title: Deep Containers
pages:
  - id: p1
    name: P1
    topology:
      containers:
        - id: c1
          kind: aws_cloud
          label: Cloud
        - id: c2
          kind: region
          label: Region
          parent: c1
        - id: c3
          kind: vpc
          label: VPC
          parent: c2
        - id: c4
          kind: private_subnet
          label: Subnet
          parent: c3
      nodes: []
      edges: []
"#;
    let shallow_limits = DocumentLimits {
        max_nesting_depth: 3,
        ..Default::default()
    };
    let deep_res = parse_yaml_with_limits(deep_yaml, shallow_limits);
    assert!(matches!(
        deep_res,
        Err(SchemaError::ValidationFailed { ref report })
            if report
                .issues
                .iter()
                .any(|i| i.code == error_codes::NESTING_DEPTH_EXCEEDED)
    ));
}
