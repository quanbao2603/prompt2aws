use std::path::PathBuf;

use p2a_catalog::{
    parse_curated_rules_yaml, parse_generated_catalog_json, CatalogAssetMode, CatalogOrigin,
    CatalogRegistry, EMBEDDED_BASELINE_CATALOG_JSON, EMBEDDED_CURATED_RULES_YAML,
};
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::{parse_yaml, CatalogEntryKind, Severity};
use p2a_validator::{validator_codes, ArchitectureValidator, ValidatorOptions};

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
fn golden_aws_workload_discovery_passes_with_zero_blocking_errors() -> TestResult {
    let registry = CatalogRegistry::load_embedded_baseline()?;
    let validator = ArchitectureValidator::new(&registry);

    let yaml = workspace_fixture("schema/aws-workload-discovery.p2a.yaml")?;
    let doc = parse_yaml(&yaml)?;
    let snapshot_before = doc.clone();

    let report = validator.validate(&doc, ValidatorOptions { strict_aws: true });

    // Validator must NEVER mutate input document.
    assert_eq!(doc, snapshot_before);

    // Zero blocking errors on Golden Fixture #1!
    let errors: Vec<_> = report.errors().collect();
    assert!(
        errors.is_empty(),
        "expected 0 blocking errors on Golden Fixture #1, got: {errors:#?}"
    );

    // Contextual VPC placement warning for ECR inside private_subnet should surface as Warning.
    assert!(report
        .warnings()
        .any(|w| w.code == validator_codes::CONTEXTUAL_VPC_PLACEMENT));
    assert!(report
        .warnings()
        .any(|w| w.code == validator_codes::BP_MISSING_NAT_OR_ENDPOINT));

    Ok(())
}

#[test]
fn golden_logical_architecture_has_zero_errors_and_zero_false_positive_aws_warnings() -> TestResult
{
    let registry = CatalogRegistry::load_embedded_baseline()?;
    let validator = ArchitectureValidator::new(&registry);

    let yaml = workspace_fixture("schema/logical-architecture.p2a.yaml")?;
    let doc = parse_yaml(&yaml)?;
    let report = validator.validate(&doc, ValidatorOptions { strict_aws: true });

    assert!(!report.has_errors());
    assert_eq!(report.warnings().count(), 0);
    Ok(())
}

#[test]
fn blocks_invalid_aws_container_hierarchy() -> TestResult {
    let registry = CatalogRegistry::load_embedded_baseline()?;
    let validator = ArchitectureValidator::new(&registry);

    let bad_yaml = r#"
schema_version: 1
meta:
  id: "bad_hierarchy"
  title: "Bad Hierarchy"
pages:
  - id: "page_main"
    name: "Bad"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "orphan_sub", kind: "private_subnet", label: "Floating Subnet" }
        - { id: "nested_vpc", kind: "vpc", label: "VPC Inside Subnet", parent: "orphan_sub" }
        - { id: "reg", kind: "region", label: "us-east-1" }
        - { id: "cloud_in_reg", kind: "aws_cloud", label: "Cloud Inside Region", parent: "reg" }
        - { id: "onprem_in_vpc", kind: "on_premises", label: "DC Inside VPC", parent: "nested_vpc" }
"#;
    let doc = parse_yaml(bad_yaml)?;
    let report = validator.validate(&doc, ValidatorOptions::default());

    let hierarchy_errors: Vec<_> = report
        .errors()
        .filter(|e| e.code == validator_codes::INVALID_CONTAINER_HIERARCHY)
        .collect();
    assert_eq!(hierarchy_errors.len(), 4);
    Ok(())
}

#[test]
fn blocks_forbidden_aws_node_scope_and_enforces_strict_vpc_boundary() -> TestResult {
    let registry = CatalogRegistry::load_embedded_baseline()?;
    let validator = ArchitectureValidator::new(&registry);

    let bad_yaml = r#"
schema_version: 1
meta:
  id: "bad_scope"
  title: "Bad Scope"
pages:
  - id: "page_main"
    name: "Bad Scope"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "vpc", kind: "vpc", label: "VPC", parent: "cloud" }
        - { id: "priv", kind: "private_subnet", label: "Private Subnet", parent: "vpc" }
        - { id: "pub", kind: "public_subnet", label: "Public Subnet", parent: "vpc" }
      nodes:
        - id: "cf_bad"
          label: "CloudFront in Private Subnet"
          parent: "priv"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-cloudfront", kind: "service", slug: "amazon-cloudfront" }
        - id: "s3_bad"
          label: "S3 in Private Subnet"
          parent: "priv"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", slug: "amazon-simple-storage-service" }
        - id: "iam_bad"
          label: "IAM in Public Subnet"
          parent: "pub"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:security-identity:aws-identity-and-access-management", kind: "service", slug: "aws-identity-and-access-management" }
        - id: "rds_outside"
          label: "RDS Outside VPC"
          parent: "cloud"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: "service", slug: "amazon-rds" }
"#;
    let doc = parse_yaml(bad_yaml)?;

    let default_report = validator.validate(&doc, ValidatorOptions { strict_aws: false });
    let scope_errors: Vec<_> = default_report
        .errors()
        .filter(|e| e.code == validator_codes::INVALID_AWS_SCOPE)
        .collect();
    assert_eq!(scope_errors.len(), 3);
    assert!(default_report
        .warnings()
        .any(|w| w.code == validator_codes::MISSING_VPC_BOUNDARY));

    let strict_report = validator.validate(&doc, ValidatorOptions { strict_aws: true });
    assert!(strict_report
        .errors()
        .any(|e| e.code == validator_codes::MISSING_VPC_BOUNDARY));
    Ok(())
}

#[test]
fn reports_unknown_entry_with_fuzzy_suggestion_and_unknown_curated_rule_as_warning() -> TestResult {
    let mut catalog = parse_generated_catalog_json(EMBEDDED_BASELINE_CATALOG_JSON)?;
    catalog.icons.push(CatalogIconEntry {
        id: "service:compute:aws-brand-new-2026".to_string(),
        kind: CatalogEntryKind::Service,
        name: "AWS Brand New 2026".to_string(),
        full_name: None,
        slug: "aws-brand-new-2026".to_string(),
        category: Some("compute".to_string()),
        service_entry_id: None,
        aka: None,
        asset: "icons/services/compute/aws-brand-new-2026.svg".to_string(),
        asset_dark: None,
    });
    let rules = parse_curated_rules_yaml(EMBEDDED_CURATED_RULES_YAML)?;
    let registry = CatalogRegistry::from_parts(
        catalog,
        rules,
        CatalogAssetMode::MetadataOnly,
        CatalogOrigin::InMemoryArchive,
    )?;
    let validator = ArchitectureValidator::new(&registry);

    let yaml = r#"
schema_version: 1
meta:
  id: "fallback_and_typo"
  title: "Fallback And Typo"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "cloud", kind: "aws_cloud", label: "AWS Cloud" }
      nodes:
        - id: "typo_fn"
          label: "Typo Lambda"
          parent: "cloud"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambdaa", kind: "service", slug: "aws-lambdaa" }
        - id: "new_svc"
          label: "New AWS Service"
          parent: "cloud"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-brand-new-2026", kind: "service", slug: "aws-brand-new-2026" }
      edges:
        - { id: "e1", from: "typo_fn", to: "new_svc" }
"#;
    let doc = parse_yaml(yaml)?;
    let report = validator.validate(&doc, ValidatorOptions::default());

    let typo_err = report
        .errors()
        .find(|e| e.code == validator_codes::UNKNOWN_CATALOG_ENTRY)
        .ok_or("expected UNKNOWN_CATALOG_ENTRY")?;
    assert!(typo_err.message.contains("service:compute:aws-lambda"));

    let fallback_warn = report
        .warnings()
        .find(|w| w.code == validator_codes::UNKNOWN_CURATED_RULE)
        .ok_or("expected UNKNOWN_CURATED_RULE warning")?;
    assert_eq!(fallback_warn.severity, Severity::Warning);
    Ok(())
}

#[test]
fn emits_non_blocking_best_practice_warnings_for_public_db_and_isolated_node() -> TestResult {
    let registry = CatalogRegistry::load_embedded_baseline()?;
    let validator = ArchitectureValidator::new(&registry);

    let yaml = r#"
schema_version: 1
meta:
  id: "bp_warnings"
  title: "Best Practice Warnings"
pages:
  - id: "page_main"
    name: "BP"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "vpc", kind: "vpc", label: "VPC", parent: "cloud" }
        - { id: "pub", kind: "public_subnet", label: "Public Subnet", parent: "vpc" }
      nodes:
        - id: "pub_rds"
          label: "Public RDS"
          parent: "pub"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: "service", slug: "amazon-rds" }
        - id: "lonely_fn"
          label: "Lonely Lambda"
          parent: "cloud"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", slug: "aws-lambda" }
"#;
    let doc = parse_yaml(yaml)?;
    let report = validator.validate(&doc, ValidatorOptions::default());

    assert!(!report.has_errors());
    assert!(report
        .warnings()
        .any(|w| w.code == validator_codes::BP_PUBLIC_DATABASE));
    assert!(report
        .warnings()
        .any(|w| w.code == validator_codes::BP_ISOLATED_NODE));
    Ok(())
}
