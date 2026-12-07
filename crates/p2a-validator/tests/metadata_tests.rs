use p2a_catalog::CatalogRegistry;
use p2a_schema::{parse_yaml, Severity};
use p2a_validator::{validator_codes, ArchitectureValidator, ValidatorOptions};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn non_string_description_metadata_warns_without_mutating_document() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let yaml = r#"
schema_version: 1
meta:
  id: "non_string_desc_meta"
  title: "Metadata Description Warning"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["logical"]
    topology:
      containers:
        - id: "grp_bad_obj"
          kind: "component_group"
          label: "Object Metadata"
          metadata:
            description: { summary: "nested object" }
        - id: "grp_ok_str"
          kind: "component_group"
          label: "String Metadata"
          metadata:
            description: "Valid string description"
      nodes:
        - id: "n_bad_num"
          kind: "service"
          label: "Number Metadata"
          metadata:
            description: 42
        - id: "n_bad_arr"
          kind: "service"
          label: "Array Metadata"
          metadata:
            description: ["a", "b"]
        - id: "n_bad_bool"
          kind: "service"
          label: "Bool Metadata"
          metadata:
            description: true
        - id: "n_bad_null"
          kind: "service"
          label: "Null Metadata"
          metadata:
            description: null
        - id: "n_ok_str"
          kind: "service"
          label: "String Metadata Node"
          metadata:
            description: "Valid node description"
"#;

    let doc = parse_yaml(yaml)?;
    let snapshot = doc.clone();
    let report = validator.validate(&doc, ValidatorOptions::default());

    assert_eq!(
        doc, snapshot,
        "validator must never mutate or coerce metadata"
    );
    assert!(
        !report.has_errors(),
        "warning must be non-blocking: {:?}",
        report.issues
    );

    let warnings: Vec<_> = report
        .issues
        .iter()
        .filter(|i| i.code == validator_codes::NON_STRING_DESCRIPTION_METADATA)
        .collect();
    assert_eq!(warnings.len(), 5, "got warnings: {warnings:?}");
    for issue in &warnings {
        assert_eq!(issue.severity, Severity::Warning);
        assert!(issue.path.ends_with(".metadata.description"));
    }
    assert!(warnings.iter().any(|w| w.path.contains("containers[0]")));
    assert!(warnings.iter().any(|w| w.path.contains("nodes[0]")));
    assert!(warnings.iter().any(|w| w.path.contains("nodes[1]")));
    assert!(warnings.iter().any(|w| w.path.contains("nodes[2]")));
    assert!(warnings.iter().any(|w| w.path.contains("nodes[3]")));

    Ok(())
}
