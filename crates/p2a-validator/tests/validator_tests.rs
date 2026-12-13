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

#[test]
fn unmigrated_legacy_aws_official_catalog_id_warns_and_enforces_layer2_and_layer3() -> TestResult {
    use std::collections::BTreeMap;

    use p2a_schema::layout::LayoutOverrides;
    use p2a_schema::{
        ArchitectureDocument, ArchitecturePage, CatalogRef, Container, ContainerKind, DocumentMeta,
        FlowDirection, Node, NodeKind, Topology, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
    };

    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    // Construct an in-memory document with unmigrated legacy `catalog_id: "aws-official"` and
    // empty `profiles` to verify:
    // 1. `context.rs::is_aws_profile_active` activates AWS validation for legacy catalog IDs.
    // 2. Layer 2 emits `VALIDATOR_LEGACY_CATALOG_ID` warning AND still catches unknown entries.
    // 3. Layer 3 still catches S3 placed inside a private subnet as `VALIDATOR_INVALID_AWS_SCOPE`.
    let doc = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "legacy_unmigrated".to_string(),
            title: "Legacy Unmigrated AWS".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Main".to_string(),
            direction: FlowDirection::Lr,
            profiles: Vec::new(),
            topology: Topology {
                containers: vec![
                    Container {
                        id: "cloud".to_string(),
                        kind: ContainerKind::AwsCloud,
                        label: "AWS Cloud".to_string(),
                        subtitle: None,
                        parent: None,
                        icon_ref: None,
                        border_style: None,
                        metadata: BTreeMap::new(),
                        iac: None,
                        aws_ref: None,
                    },
                    Container {
                        id: "vpc_main".to_string(),
                        kind: ContainerKind::Vpc,
                        label: "VPC".to_string(),
                        subtitle: None,
                        parent: Some("cloud".to_string()),
                        icon_ref: None,
                        border_style: None,
                        metadata: BTreeMap::new(),
                        iac: None,
                        aws_ref: None,
                    },
                    Container {
                        id: "priv_sub".to_string(),
                        kind: ContainerKind::PrivateSubnet,
                        label: "Private Subnet".to_string(),
                        subtitle: None,
                        parent: Some("vpc_main".to_string()),
                        icon_ref: None,
                        border_style: None,
                        metadata: BTreeMap::new(),
                        iac: None,
                        aws_ref: None,
                    },
                ],
                nodes: vec![
                    Node {
                        id: "s3_in_priv".to_string(),
                        kind: NodeKind::Service,
                        label: "S3 In Private Subnet".to_string(),
                        subtitle: None,
                        parent: Some("priv_sub".to_string()),
                        catalog_ref: Some(CatalogRef {
                            catalog_id: "aws-official".to_string(),
                            entry_id: "service:storage:amazon-simple-storage-service".to_string(),
                            kind: CatalogEntryKind::Service,
                            category: Some("storage".to_string()),
                            slug: "amazon-simple-storage-service".to_string(),
                            asset: None,
                            service_entry_id: None,
                            aliases: Vec::new(),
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
                    Node {
                        id: "typo_legacy".to_string(),
                        kind: NodeKind::Service,
                        label: "Typo Service".to_string(),
                        subtitle: None,
                        parent: Some("cloud".to_string()),
                        catalog_ref: Some(CatalogRef {
                            catalog_id: "aws-official".to_string(),
                            entry_id: "service:compute:aws-does-not-exist".to_string(),
                            kind: CatalogEntryKind::Service,
                            category: Some("compute".to_string()),
                            slug: "aws-does-not-exist".to_string(),
                            asset: None,
                            service_entry_id: None,
                            aliases: Vec::new(),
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
                ],
                edges: Vec::new(),
                annotations: Vec::new(),
            },
            layout_overrides: LayoutOverrides::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    };

    let report = validator.validate(&doc, ValidatorOptions::default());

    assert_eq!(
        report
            .warnings()
            .filter(|w| w.code == validator_codes::LEGACY_CATALOG_ID)
            .count(),
        2,
        "expected LEGACY_CATALOG_ID warning for both unmigrated nodes: {:?}",
        report.issues
    );
    assert!(
        report
            .errors()
            .any(|e| e.code == validator_codes::UNKNOWN_CATALOG_ENTRY
                && e.message.contains("typo_legacy")),
        "Layer 2 must catch unknown catalog entry even on legacy catalog_id: {:?}",
        report.issues
    );
    assert!(
        report
            .errors()
            .any(|e| e.code == validator_codes::INVALID_AWS_SCOPE
                && e.message.contains("s3_in_priv")),
        "Layer 3 must catch S3 inside private_subnet even on legacy catalog_id: {:?}",
        report.issues
    );

    // Also verify implicit AWS profile activation when a page has NO AWS containers and ONLY
    // a node with legacy `aws-official` catalog_id.
    let mut node_only_doc = doc;
    node_only_doc.pages[0].topology.containers.clear();
    node_only_doc.pages[0].topology.nodes.truncate(1);
    node_only_doc.pages[0].topology.nodes[0].parent = None;
    node_only_doc.pages[0].topology.nodes[0].catalog_ref = Some(CatalogRef {
        catalog_id: "aws-official".to_string(),
        entry_id: "service:databases:amazon-rds".to_string(),
        kind: CatalogEntryKind::Service,
        category: Some("databases".to_string()),
        slug: "amazon-rds".to_string(),
        asset: None,
        service_entry_id: None,
        aliases: Vec::new(),
        catalog_content_hash: None,
    });
    let node_only_report = validator.validate(
        &node_only_doc,
        ValidatorOptions {
            strict_aws: true,
            include_best_practices: true,
        },
    );
    assert!(
        node_only_report
            .errors()
            .any(|e| e.code == validator_codes::MISSING_VPC_BOUNDARY),
        "page with legacy aws-official node must implicitly activate AWS profile validation: {:?}",
        node_only_report.issues
    );
    Ok(())
}

#[test]
fn best_practices_consults_catalog_semantic_tags_for_custom_curated_services() -> TestResult {
    let base = CatalogRegistry::from_embedded()?;
    let mut catalog = base.catalog().clone();
    catalog.icons.push(CatalogIconEntry {
        id: "service:databases:amazon-custom-ledger".to_string(),
        kind: CatalogEntryKind::Service,
        name: "Amazon Custom Ledger".to_string(),
        full_name: None,
        slug: "amazon-custom-ledger".to_string(),
        category: Some("databases".to_string()),
        service_entry_id: None,
        aka: None,
        asset: "icons/services/databases/amazon-custom-ledger.svg".to_string(),
        asset_dark: None,
    });
    catalog.icons.push(CatalogIconEntry {
        id: "resource:networking-content-delivery:custom-private-egress-gw".to_string(),
        kind: CatalogEntryKind::Resource,
        name: "Custom Egress Gateway".to_string(),
        full_name: None,
        slug: "custom-private-egress-gw".to_string(),
        category: Some("networking-content-delivery".to_string()),
        service_entry_id: None,
        aka: None,
        asset: "icons/resources/networking-content-delivery/custom-private-egress-gw.svg"
            .to_string(),
        asset_dark: None,
    });

    let mut rules = base.rules().clone();
    let custom_rules_yaml = r#"
schema_version: 1
services:
  "service:databases:amazon-custom-ledger":
    scope: subnet
    allowed_parent_kinds: [vpc, availability_zone, private_subnet, public_subnet]
    capabilities: { can_render: true }
    semantic_tags: [database, stateful]
    short_label: "Custom Ledger"
    description: "Custom managed database service for semantic tag validation."
  "resource:networking-content-delivery:custom-private-egress-gw":
    scope: subnet
    allowed_parent_kinds: [vpc, availability_zone, public_subnet]
    capabilities: { can_render: true }
    semantic_tags: [network, private-egress, vpc]
    short_label: "Custom Egress"
    description: "Custom outbound egress gateway for private subnets."
"#;
    let extra_rules = CatalogRegistry::parse_curated_rules_yaml(custom_rules_yaml)?;
    rules.services.extend(extra_rules.services);

    let registry = CatalogRegistry::from_parts(catalog, rules, CatalogAssetMode::MetadataOnly)?;
    let validator = ArchitectureValidator::new(&registry);

    let yaml = r#"
schema_version: 1
meta:
  id: "semantic_tag_bp"
  title: "Semantic Tag Best Practices"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "vpc", kind: "vpc", label: "VPC", parent: "cloud" }
        - { id: "pub", kind: "public_subnet", label: "Public Subnet", parent: "vpc" }
        - { id: "priv", kind: "private_subnet", label: "Private Subnet", parent: "vpc" }
      nodes:
        - id: "custom_db"
          label: "Custom Ledger DB"
          parent: "pub"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-custom-ledger", kind: "service", category: "databases", slug: "amazon-custom-ledger" }
        - id: "custom_egress"
          label: "Custom Egress GW"
          parent: "pub"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "resource:networking-content-delivery:custom-private-egress-gw", kind: "resource", category: "networking-content-delivery", slug: "custom-private-egress-gw" }
        - id: "app_ec2"
          label: "App Worker"
          parent: "priv"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:amazon-ec2", kind: "service", category: "compute", slug: "amazon-ec2" }
        - id: "s3_bucket"
          label: "Artifacts"
          parent: "cloud"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", category: "storage", slug: "amazon-simple-storage-service" }
      edges:
        - { id: "e_out", from: "app_ec2", to: "s3_bucket" }
        - { id: "e_db", from: "app_ec2", to: "custom_db" }
        - { id: "e_gw", from: "app_ec2", to: "custom_egress" }
"#;
    let doc = parse_yaml(yaml)?;
    let report = validator.validate(&doc, ValidatorOptions::default());

    assert!(
        !report.has_errors(),
        "unexpected errors: {:?}",
        report.issues
    );
    assert!(
        report
            .warnings()
            .any(|w| w.code == validator_codes::BP_PUBLIC_DATABASE),
        "custom curated database tag must emit BP_PUBLIC_DATABASE: {:?}",
        report.issues
    );
    assert!(
        !report
            .warnings()
            .any(|w| w.code == validator_codes::BP_MISSING_NAT_OR_ENDPOINT),
        "custom curated private-egress tag must satisfy VPC egress check: {:?}",
        report.issues
    );

    Ok(())
}

#[test]
fn container_allowed_parent_kinds_and_resolution_match_validator_rules() -> TestResult {
    use p2a_schema::{Container, ContainerKind};
    use p2a_validator::{container_allowed_parent_kinds, resolve_valid_container_parent};

    let map = container_allowed_parent_kinds();
    assert_eq!(map.get("aws_cloud"), Some(&vec!["root"]));
    assert_eq!(
        map.get("vpc"),
        Some(&vec!["root", "aws_cloud", "aws_account", "region"])
    );
    assert_eq!(
        map.get("private_subnet"),
        Some(&vec!["vpc", "availability_zone"])
    );
    assert_eq!(map.get("component_group"), None);

    let make_c = |id: &str, kind: ContainerKind, parent: Option<&str>| Container {
        id: id.to_string(),
        kind,
        label: id.to_string(),
        subtitle: None,
        parent: parent.map(str::to_string),
        icon_ref: None,
        border_style: None,
        metadata: Default::default(),
        iac: None,
        aws_ref: None,
    };

    // Private subnet with no VPC/AZ must fail with typed INVALID_CONTAINER_HIERARCHY error.
    let err = resolve_valid_container_parent(
        &ContainerKind::PrivateSubnet,
        &[make_c("cloud", ContainerKind::AwsCloud, None)],
        Some("cloud"),
    );
    let err = match err {
        Err(e) => e,
        Ok(other) => return Err(format!("expected hierarchy error, got {other:?}").into()),
    };
    assert_eq!(err.code(), validator_codes::INVALID_CONTAINER_HIERARCHY);
    assert!(!err.is_retryable());

    // With cloud -> region -> vpc + transparent component_group inside vpc:
    let containers = vec![
        make_c("cloud", ContainerKind::AwsCloud, None),
        make_c("reg", ContainerKind::Region, Some("cloud")),
        make_c("vpc1", ContainerKind::Vpc, Some("reg")),
        make_c("grp", ContainerKind::ComponentGroup, Some("vpc1")),
    ];
    // AWS Cloud always resolves to root even if a VPC is selected.
    assert_eq!(
        resolve_valid_container_parent(&ContainerKind::AwsCloud, &containers, Some("vpc1"))?,
        None
    );
    // VPC without valid selection prefers most-specific allowed parent (`region`).
    assert_eq!(
        resolve_valid_container_parent(&ContainerKind::Vpc, &containers, None)?,
        Some("reg".to_string())
    );
    // Private subnet placed into transparent `component_group` inside `vpc1` is valid!
    assert_eq!(
        resolve_valid_container_parent(&ContainerKind::PrivateSubnet, &containers, Some("grp"))?,
        Some("grp".to_string())
    );
    // Component group inherits selected container or root if none selected.
    assert_eq!(
        resolve_valid_container_parent(&ContainerKind::ComponentGroup, &containers, Some("vpc1"))?,
        Some("vpc1".to_string())
    );
    assert_eq!(
        resolve_valid_container_parent(&ContainerKind::ComponentGroup, &containers, None)?,
        None
    );
    Ok(())
}

#[test]
fn annotations_note_callout_legend_pass_under_strict_aws_without_catalog_errors() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let doc = parse_yaml(
        r#"
schema_version: 1
meta:
  id: "strict_aws_with_annotations"
  title: "Strict AWS with Annotations"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "cloud", kind: "aws_cloud", label: "AWS Cloud" }
        - { id: "reg", kind: "region", label: "us-east-1", parent: "cloud" }
        - { id: "vpc", kind: "vpc", label: "Main VPC", parent: "reg" }
        - { id: "priv", kind: "private_subnet", label: "Private Subnet", parent: "vpc" }
      nodes:
        - id: "fn_api"
          kind: "service"
          label: "AWS Lambda"
          parent: "priv"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:aws-lambda"
            kind: "service"
            category: "compute"
            slug: "aws-lambda"
        - id: "db_main"
          kind: "database"
          label: "Amazon DynamoDB"
          parent: "reg"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:databases:amazon-dynamodb"
            kind: "service"
            category: "databases"
            slug: "amazon-dynamodb"
      edges:
        - { id: "e_fn_db", from: "fn_api", to: "db_main", relation: "data_write" }
      annotations:
        - { id: "note_1", kind: "note", text: "Sticky note", attach_to: "fn_api", parent: "vpc" }
        - { id: "callout_1", kind: "callout", text: "SLI target < 100ms", attach_to: "e_fn_db", parent: "vpc" }
        - { id: "legend_1", kind: "legend", text: "Purple = VPC\nGreen = Subnet" }
"#,
    )?;

    let report = validator.validate(
        &doc,
        ValidatorOptions {
            strict_aws: true,
            include_best_practices: true,
        },
    );
    assert!(
        !report.has_errors(),
        "strict_aws=true must allow Note/Callout/Legend annotations without errors: {:?}",
        report.issues
    );
    assert!(
        !report
            .issues
            .iter()
            .any(|i| i.code == validator_codes::MISSING_CATALOG_REF
                || i.code == validator_codes::UNKNOWN_CATALOG_ENTRY),
        "annotations must not trigger catalog warnings/errors: {:?}",
        report.issues
    );
    Ok(())
}
