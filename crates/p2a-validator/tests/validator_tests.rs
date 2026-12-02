use std::path::PathBuf;

use p2a_catalog::{CatalogAssetMode, CatalogRegistry};
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::{parse_yaml, CatalogEntryKind};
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
fn golden_aws_fixture_has_zero_blocking_errors_and_preserves_document() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let yaml = workspace_fixture("schema/aws-workload-discovery.p2a.yaml")?;
    let doc = parse_yaml(&yaml)?;
    let snapshot = doc.clone();

    let report = validator.validate(&doc, ValidatorOptions::default());

    assert_eq!(doc, snapshot, "validator must never mutate the document");
    let errors: Vec<_> = report.errors().collect();
    assert!(
        errors.is_empty(),
        "expected 0 blocking errors on Golden Fixture #1, got: {errors:?}"
    );
    // ECR inside private_subnet should emit contextual warning, NOT blocking error
    assert!(report
        .warnings()
        .any(|w| w.code == validator_codes::CONTEXTUAL_VPC_PLACEMENT));
    // Private subnet calling outside VPC without NAT/VPCE emits non-blocking best practice warning
    assert!(report
        .warnings()
        .any(|w| w.code == validator_codes::BP_MISSING_NAT_OR_ENDPOINT));
    Ok(())
}

#[test]
fn golden_logical_fixture_skips_aws_rules_with_zero_errors_and_zero_aws_warnings() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let yaml = workspace_fixture("schema/logical-architecture.p2a.yaml")?;
    let doc = parse_yaml(&yaml)?;
    let report = validator.validate(&doc, ValidatorOptions::default());

    assert!(!report.has_errors());
    assert!(
        report.warnings().count() == 0,
        "logical page must not receive false-positive AWS warnings: {:?}",
        report.issues
    );
    Ok(())
}

#[test]
fn catches_invalid_container_hierarchy() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let bad_yaml = r#"
schema_version: 1
meta:
  id: "bad_hierarchy"
  title: "Bad Hierarchy"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "orphan_subnet", kind: "private_subnet", label: "Floating Subnet" }
        - { id: "nested_vpc", kind: "vpc", label: "VPC inside Subnet", parent: "orphan_subnet" }
        - { id: "bad_onprem", kind: "on_premises", label: "OnPrem inside VPC", parent: "nested_vpc" }
"#;
    let doc = parse_yaml(bad_yaml)?;
    let report = validator.validate(&doc, ValidatorOptions::default());
    let hierarchy_errors: Vec<_> = report
        .errors()
        .filter(|e| e.code == validator_codes::INVALID_CONTAINER_HIERARCHY)
        .collect();
    assert_eq!(hierarchy_errors.len(), 3);
    Ok(())
}

#[test]
fn catches_hard_aws_scope_violations() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let bad_yaml = r#"
schema_version: 1
meta:
  id: "bad_scope"
  title: "Bad Scope"
pages:
  - id: "page_main"
    name: "Main"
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
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking-content-delivery:amazon-cloudfront", kind: "service", category: "networking-content-delivery", slug: "amazon-cloudfront" }
        - id: "s3_bad"
          label: "S3 in Private Subnet"
          parent: "priv"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", category: "storage", slug: "amazon-simple-storage-service" }
        - id: "iam_bad"
          label: "IAM in Public Subnet"
          parent: "pub"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:security-identity:aws-identity-and-access-management", kind: "service", category: "security-identity", slug: "aws-identity-and-access-management" }
"#;
    let doc = parse_yaml(bad_yaml)?;
    let report = validator.validate(&doc, ValidatorOptions::default());
    let scope_errors: Vec<_> = report
        .errors()
        .filter(|e| e.code == validator_codes::INVALID_AWS_SCOPE)
        .collect();
    assert_eq!(scope_errors.len(), 3);
    Ok(())
}

#[test]
fn reports_unknown_entry_with_fuzzy_suggestion_and_uncurated_fallback_warning() -> TestResult {
    let base = CatalogRegistry::from_embedded()?;
    let mut catalog = base.catalog().clone();
    catalog.icons.push(CatalogIconEntry {
        id: "service:compute:aws-brand-new-uncurated".to_string(),
        kind: CatalogEntryKind::Service,
        name: "AWS Brand New Uncurated".to_string(),
        full_name: None,
        slug: "aws-brand-new-uncurated".to_string(),
        category: Some("compute".to_string()),
        service_entry_id: None,
        aka: None,
        asset: "icons/services/compute/aws-brand-new-uncurated.svg".to_string(),
        asset_dark: None,
    });
    let registry = CatalogRegistry::from_parts(
        catalog,
        base.rules().clone(),
        CatalogAssetMode::MetadataOnly,
    )?;
    let validator = ArchitectureValidator::new(&registry);

    let yaml = r#"
schema_version: 1
meta:
  id: "catalog_checks"
  title: "Catalog Checks"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "cloud", kind: "aws_cloud", label: "AWS Cloud" }
      nodes:
        - id: "typo_lambda"
          label: "Typo Lambda"
          parent: "cloud"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambdaa", kind: "service", category: "compute", slug: "aws-lambdaa" }
        - id: "new_svc"
          label: "New Uncurated Service"
          parent: "cloud"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-brand-new-uncurated", kind: "service", category: "compute", slug: "aws-brand-new-uncurated" }
"#;
    let doc = parse_yaml(yaml)?;
    let report = validator.validate(&doc, ValidatorOptions::default());

    let typo_err = report
        .errors()
        .find(|e| e.code == validator_codes::UNKNOWN_CATALOG_ENTRY)
        .ok_or("expected UNKNOWN_CATALOG_ENTRY")?;
    assert!(
        typo_err.message.contains("service:compute:aws-lambda"),
        "expected fuzzy suggestion in error message: {}",
        typo_err.message
    );

    assert!(report
        .warnings()
        .any(|w| w.code == validator_codes::UNKNOWN_CURATED_RULE));
    Ok(())
}

#[test]
fn emits_best_practice_warning_for_public_database_and_isolated_node() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let yaml = r#"
schema_version: 1
meta:
  id: "bp_test"
  title: "BP Test"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "vpc", kind: "vpc", label: "VPC", parent: "cloud" }
        - { id: "pub", kind: "public_subnet", label: "Public Subnet", parent: "vpc" }
      nodes:
        - id: "rds_pub"
          label: "RDS Public"
          parent: "pub"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: "service", category: "databases", slug: "amazon-rds" }
        - id: "lonely_lambda"
          label: "Isolated Lambda"
          parent: "cloud"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", category: "compute", slug: "aws-lambda" }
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
