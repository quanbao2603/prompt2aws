use std::collections::BTreeMap;

use p2a_catalog::{CatalogAssetMode, CatalogRegistry};
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::{
    parse_yaml, Annotation, AnnotationKind, ArchitectureDocument, ArchitecturePage, AwsRefSource,
    AwsResourceRef, AwsScope, CatalogEntryKind, CatalogRef, Container, ContainerKind, DocumentMeta,
    Edge, EdgeDirection, FlowDirection, Node, NodeKind, Severity, Topology, CURRENT_SCHEMA_VERSION,
    CURRENT_SPEC_REVISION, MAX_AI_PAGE_DESCRIPTION_BYTES, MAX_EDGE_DESCRIPTION_BYTES,
};
use p2a_validator::context::PageContext;
use p2a_validator::{quality_targets, validator_codes, ArchitectureValidator, ValidatorOptions};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn base_doc(profiles: Vec<String>, topology: Topology) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "dqa2_test_doc".to_string(),
            title: "DQA-2 Test".to_string(),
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
            profiles,
            topology,
            layout_overrides: LayoutOverrides::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    }
}

fn make_container(id: &str, kind: ContainerKind, label: &str, parent: Option<&str>) -> Container {
    Container {
        id: id.to_string(),
        kind,
        label: label.to_string(),
        subtitle: None,
        parent: parent.map(str::to_string),
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    }
}

fn make_node(
    id: &str,
    kind: NodeKind,
    label: &str,
    parent: Option<&str>,
    catalog_ref: Option<CatalogRef>,
) -> Node {
    Node {
        id: id.to_string(),
        kind,
        label: label.to_string(),
        subtitle: None,
        parent: parent.map(str::to_string),
        catalog_ref,
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    }
}

fn aws_service_ref(category: &str, slug: &str) -> CatalogRef {
    CatalogRef {
        catalog_id: "aws-icons".to_string(),
        entry_id: format!("service:{category}:{slug}"),
        kind: CatalogEntryKind::Service,
        category: Some(category.to_string()),
        slug: slug.to_string(),
        asset: None,
        service_entry_id: None,
        aliases: Vec::new(),
        catalog_content_hash: None,
    }
}

#[test]
fn empty_container_warns_only_when_truly_empty_and_never_mutates() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let doc = base_doc(
        vec!["logical".to_string()],
        Topology {
            containers: vec![
                make_container(
                    "c_empty",
                    ContainerKind::ComponentGroup,
                    "Empty Group",
                    None,
                ),
                make_container(
                    "c_has_node",
                    ContainerKind::ComponentGroup,
                    "Has Node",
                    None,
                ),
                make_container(
                    "c_has_ann_parent",
                    ContainerKind::ComponentGroup,
                    "Has Ann Parent",
                    None,
                ),
                make_container(
                    "c_has_ann_attach",
                    ContainerKind::ComponentGroup,
                    "Has Ann Attach",
                    None,
                ),
                make_container(
                    "c_has_edge_ref",
                    ContainerKind::ComponentGroup,
                    "Has Edge Ref",
                    None,
                ),
                make_container(
                    "c_has_child_container",
                    ContainerKind::ComponentGroup,
                    "Has Child Container",
                    None,
                ),
                make_container(
                    "c_nested_empty",
                    ContainerKind::ComponentGroup,
                    "Nested Empty",
                    Some("c_has_child_container"),
                ),
            ],
            nodes: vec![make_node(
                "n_worker",
                NodeKind::System,
                "Worker",
                Some("c_has_node"),
                None,
            )],
            edges: vec![Edge {
                id: "e_to_container".to_string(),
                from: "n_worker".to_string(),
                to: "c_has_edge_ref".to_string(),
                label: Some("Dispatch".to_string()),
                description: None,
                direction: EdgeDirection::OneWay,
                relation: None,
                style: None,
                iac_dependency: None,
                simulation_action: None,
            }],
            annotations: vec![
                Annotation {
                    id: "ann_parent".to_string(),
                    kind: AnnotationKind::Note,
                    text: "Owned note".to_string(),
                    attach_to: None,
                    parent: Some("c_has_ann_parent".to_string()),
                },
                Annotation {
                    id: "ann_attach".to_string(),
                    kind: AnnotationKind::Callout,
                    text: "Attached callout".to_string(),
                    attach_to: Some("c_has_ann_attach".to_string()),
                    parent: None,
                },
            ],
        },
    );

    let snapshot = doc.clone();
    let report = validator.validate(&doc, ValidatorOptions::default());

    assert_eq!(
        doc, snapshot,
        "validator must never delete or mutate empty containers"
    );
    assert!(
        !report.has_errors(),
        "empty container warning must not block: {:?}",
        report.issues
    );

    let empty_warnings: Vec<_> = report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_EMPTY_CONTAINER)
        .collect();
    assert_eq!(empty_warnings.len(), 2, "got: {empty_warnings:?}");
    assert!(empty_warnings
        .iter()
        .any(|w| w.path == "pages[0].topology.containers[0]"));
    assert!(empty_warnings
        .iter()
        .any(|w| w.path == "pages[0].topology.containers[6]"));
    Ok(())
}

#[test]
fn orphan_aws_node_targets_only_curated_regional_nodes_at_root() -> TestResult {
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

    let doc = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: vec![
                make_container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None),
                make_container(
                    "reg_east",
                    ContainerKind::Region,
                    "US East 1",
                    Some("aws_cloud"),
                ),
            ],
            nodes: vec![
                // 0: Curated Regional node at root -> MUST warn BP_ORPHAN_AWS_NODE
                make_node(
                    "lambda_root",
                    NodeKind::Service,
                    "Orphan Lambda",
                    None,
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                // 1: Curated Regional node properly inside region -> MUST NOT warn
                make_node(
                    "lambda_in_reg",
                    NodeKind::Service,
                    "Scoped Lambda",
                    Some("reg_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                // 2: Global IAM at root -> MUST NOT warn BP_ORPHAN_AWS_NODE
                make_node(
                    "iam_root",
                    NodeKind::Service,
                    "IAM Role",
                    None,
                    Some(aws_service_ref(
                        "security-identity",
                        "aws-identity-and-access-management",
                    )),
                ),
                // 3: Global Route53 at root -> MUST NOT warn BP_ORPHAN_AWS_NODE
                make_node(
                    "r53_root",
                    NodeKind::Service,
                    "Route 53",
                    None,
                    Some(aws_service_ref(
                        "networking-content-delivery",
                        "amazon-route-53",
                    )),
                ),
                // 4: Global CloudFront at root -> MUST NOT warn BP_ORPHAN_AWS_NODE
                make_node(
                    "cf_root",
                    NodeKind::Service,
                    "CloudFront",
                    None,
                    Some(aws_service_ref(
                        "networking-content-delivery",
                        "amazon-cloudfront",
                    )),
                ),
                // 5: External actor (no catalog_ref) -> MUST NOT warn BP_ORPHAN_AWS_NODE
                make_node("dev_actor", NodeKind::Actor, "Developer", None, None),
                // 6: External system -> MUST NOT warn BP_ORPHAN_AWS_NODE
                make_node("github", NodeKind::ExternalSystem, "GitHub", None, None),
                // 7: general-icons -> MUST NOT warn BP_ORPHAN_AWS_NODE
                make_node(
                    "users_icon",
                    NodeKind::Resource,
                    "End Users",
                    None,
                    Some(CatalogRef {
                        catalog_id: "aws-icons".to_string(),
                        entry_id: "resource:general-icons:users".to_string(),
                        kind: CatalogEntryKind::Resource,
                        category: Some("general-icons".to_string()),
                        slug: "users".to_string(),
                        asset: None,
                        service_entry_id: None,
                        aliases: Vec::new(),
                        catalog_content_hash: None,
                    }),
                ),
                // 8: Uncurated fallback entry -> MUST NOT warn BP_ORPHAN_AWS_NODE
                make_node(
                    "fallback_svc",
                    NodeKind::Service,
                    "New Uncurated",
                    None,
                    Some(aws_service_ref("compute", "aws-brand-new-uncurated")),
                ),
                // 9: Unknown slug -> MUST NOT warn BP_ORPHAN_AWS_NODE
                make_node(
                    "unknown_svc",
                    NodeKind::Service,
                    "Unknown Service",
                    None,
                    Some(aws_service_ref("compute", "aws-does-not-exist-xyz")),
                ),
            ],
            edges: Vec::new(),
            annotations: Vec::new(),
        },
    );

    let report = validator.validate(&doc, ValidatorOptions::default());
    let orphan_warnings: Vec<_> = report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_ORPHAN_AWS_NODE)
        .collect();
    assert_eq!(orphan_warnings.len(), 1, "got: {orphan_warnings:?}");
    assert_eq!(orphan_warnings[0].path, "pages[0].topology.nodes[0].parent");

    // Also verify root curated Regional node with 0 containers under AWS profile still warns.
    let no_container_doc = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: Vec::new(),
            nodes: vec![make_node(
                "lambda_alone",
                NodeKind::Service,
                "Lambda Alone",
                None,
                Some(aws_service_ref("compute", "aws-lambda")),
            )],
            edges: Vec::new(),
            annotations: Vec::new(),
        },
    );
    let no_container_report = validator.validate(&no_container_doc, ValidatorOptions::default());
    assert!(no_container_report
        .warnings()
        .any(|w| w.code == validator_codes::BP_ORPHAN_AWS_NODE));
    Ok(())
}

#[test]
fn ambiguous_boundary_warns_without_guessing_on_multiple_regions_or_conflicting_refs() -> TestResult
{
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let mut reg_east = make_container("reg_east", ContainerKind::Region, "US East", None);
    reg_east.aws_ref = Some(AwsResourceRef {
        arn: None,
        resource_id: None,
        region: Some("us-east-1".to_string()),
        source: AwsRefSource::Manual,
    });
    let mut reg_west = make_container("reg_west", ContainerKind::Region, "US West", None);
    reg_west.aws_ref = Some(AwsResourceRef {
        arn: None,
        resource_id: None,
        region: Some("us-west-2".to_string()),
        source: AwsRefSource::Manual,
    });

    let mut lambda_untagged = make_node(
        "lambda_untagged",
        NodeKind::Service,
        "Untagged Lambda",
        None,
        Some(aws_service_ref("compute", "aws-lambda")),
    );
    lambda_untagged.aws_ref = None;

    let mut lambda_east_root = make_node(
        "lambda_east_root",
        NodeKind::Service,
        "East Root Lambda",
        None,
        Some(aws_service_ref("compute", "aws-lambda")),
    );
    lambda_east_root.aws_ref = Some(AwsResourceRef {
        arn: None,
        resource_id: None,
        region: Some("us-east-1".to_string()),
        source: AwsRefSource::Manual,
    });

    let mut lambda_mismatch = make_node(
        "lambda_mismatch",
        NodeKind::Service,
        "Mismatched Lambda",
        Some("reg_east"),
        Some(aws_service_ref("compute", "aws-lambda")),
    );
    lambda_mismatch.aws_ref = Some(AwsResourceRef {
        arn: None,
        resource_id: None,
        region: Some("eu-west-1".to_string()),
        source: AwsRefSource::Manual,
    });

    let doc = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: vec![reg_east, reg_west],
            nodes: vec![lambda_untagged, lambda_east_root, lambda_mismatch],
            edges: Vec::new(),
            annotations: Vec::new(),
        },
    );

    let snapshot = doc.clone();
    let report = validator.validate(&doc, ValidatorOptions::default());
    assert_eq!(doc, snapshot);
    assert!(!report.has_errors());

    let ambiguous: Vec<_> = report
        .warnings()
        .filter(|w| w.code == validator_codes::AMBIGUOUS_BOUNDARY)
        .collect();
    assert_eq!(
        ambiguous.len(),
        2,
        "expected 2 ambiguous warnings: {ambiguous:?}"
    );
    assert!(ambiguous.iter().any(|w| w.path.contains("nodes[0]")));
    assert!(ambiguous.iter().any(|w| w.path.contains("nodes[2]")));

    // lambda_east_root uniquely matches reg_east by aws_ref.region -> BP_ORPHAN_AWS_NODE
    let orphans: Vec<_> = report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_ORPHAN_AWS_NODE)
        .collect();
    assert_eq!(orphans.len(), 1, "expected 1 orphan warning: {orphans:?}");
    assert!(orphans[0].path.contains("nodes[1]"));
    Ok(())
}

#[test]
fn verbose_label_thresholds_use_unicode_scalars_and_never_block_save() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    assert_eq!(quality_targets::NODE_LABEL_MAX_CHARS, 28);
    assert_eq!(quality_targets::CONTAINER_LABEL_MAX_CHARS, 32);
    assert_eq!(quality_targets::SUBTITLE_MAX_CHARS, 24);
    assert_eq!(quality_targets::EDGE_LABEL_MAX_CHARS, 42);

    // Multi-byte UTF-8 Unicode scalars (e.g. Vietnamese 'ế' is 3 UTF-8 bytes, 1 Unicode scalar).
    let exact_node = "ế".repeat(28);
    let over_node = "ế".repeat(29);
    let exact_container = "ơ".repeat(32);
    let over_container = "ơ".repeat(33);
    let exact_sub = "ư".repeat(24);
    let over_sub = "ư".repeat(25);
    let exact_edge = "ă".repeat(42);
    let over_edge = "ă".repeat(43);

    let mut c_ok = make_container(
        "c_ok",
        ContainerKind::ComponentGroup,
        &exact_container,
        None,
    );
    c_ok.subtitle = Some(exact_sub);
    let mut c_over = make_container(
        "c_over",
        ContainerKind::ComponentGroup,
        &over_container,
        None,
    );
    c_over.subtitle = Some(over_sub.clone());

    let mut n_ok = make_node("n_ok", NodeKind::System, &exact_node, Some("c_ok"), None);
    n_ok.subtitle = Some("ä".repeat(24));
    let mut n_over = make_node("n_over", NodeKind::System, &over_node, Some("c_over"), None);
    n_over.subtitle = Some(over_sub);

    let doc = base_doc(
        vec!["logical".to_string()],
        Topology {
            containers: vec![c_ok, c_over],
            nodes: vec![n_ok, n_over],
            edges: vec![
                Edge {
                    id: "e_ok".to_string(),
                    from: "n_ok".to_string(),
                    to: "n_over".to_string(),
                    label: Some(exact_edge),
                    description: None,
                    direction: EdgeDirection::OneWay,
                    relation: None,
                    style: None,
                    iac_dependency: None,
                    simulation_action: None,
                },
                Edge {
                    id: "e_over".to_string(),
                    from: "n_over".to_string(),
                    to: "n_ok".to_string(),
                    label: Some(over_edge),
                    description: None,
                    direction: EdgeDirection::OneWay,
                    relation: None,
                    style: None,
                    iac_dependency: None,
                    simulation_action: None,
                },
            ],
            annotations: Vec::new(),
        },
    );

    let report = validator.validate(&doc, ValidatorOptions::default());
    assert!(
        !report.has_errors(),
        "verbose labels must never block manual save: {:?}",
        report.issues
    );

    assert_eq!(
        report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_VERBOSE_NODE_LABEL)
            .count(),
        1
    );
    assert_eq!(
        report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_VERBOSE_CONTAINER_LABEL)
            .count(),
        1
    );
    assert_eq!(
        report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_VERBOSE_SUBTITLE)
            .count(),
        2
    );
    assert_eq!(
        report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_VERBOSE_EDGE_LABEL)
            .count(),
        1
    );
    for w in report.warnings() {
        assert_eq!(w.severity, Severity::Warning);
    }
    Ok(())
}

#[test]
fn duplicate_actor_label_warns_after_trim_case_fold_without_mutating() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let mut actor_distinct_sub = make_node("actor_sub", NodeKind::Actor, "Users", None, None);
    actor_distinct_sub.subtitle = Some("Reviewers".to_string());

    let doc = base_doc(
        vec!["logical".to_string()],
        Topology {
            containers: Vec::new(),
            nodes: vec![
                make_node("actor_1", NodeKind::Actor, "Users", None, None),
                make_node("actor_2", NodeKind::Actor, "  users  ", None, None),
                actor_distinct_sub,
                make_node("actor_dev", NodeKind::Actor, "Developer", None, None),
            ],
            edges: Vec::new(),
            annotations: Vec::new(),
        },
    );

    let snapshot = doc.clone();
    let report = validator.validate(&doc, ValidatorOptions::default());
    assert_eq!(
        doc, snapshot,
        "validator must never merge IDs or mutate actor labels"
    );
    assert!(!report.has_errors());

    let dup_warnings: Vec<_> = report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_DUPLICATE_ACTOR_LABEL)
        .collect();
    assert_eq!(
        dup_warnings.len(),
        2,
        "expected warnings on both duplicate actors: {dup_warnings:?}"
    );
    assert!(dup_warnings
        .iter()
        .any(|w| w.path == "pages[0].topology.nodes[0].label"));
    assert!(dup_warnings
        .iter()
        .any(|w| w.path == "pages[0].topology.nodes[1].label"));
    Ok(())
}

#[test]
fn component_group_transparency_across_ancestor_chain() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let yaml = r#"
schema_version: 1
meta:
  id: "component_group_transparency"
  title: "ComponentGroup Transparency"
pages:
  - id: "page_main"
    name: "Main"
    profiles: ["aws"]
    topology:
      containers:
        - { id: "grp_root", kind: "component_group", label: "Root Group" }
        - { id: "reg", kind: "region", label: "us-east-1" }
        - { id: "grp_reg_outer", kind: "component_group", label: "Outer Reg Group", parent: "reg" }
        - { id: "grp_reg_inner", kind: "component_group", label: "Inner Reg Group", parent: "grp_reg_outer" }
        - { id: "vpc", kind: "vpc", label: "VPC", parent: "reg" }
        - { id: "pub", kind: "public_subnet", label: "Public", parent: "vpc" }
        - { id: "priv", kind: "private_subnet", label: "Private", parent: "vpc" }
        - { id: "grp_pub", kind: "component_group", label: "Pub Group", parent: "pub" }
        - { id: "grp_priv", kind: "component_group", label: "Priv Group", parent: "priv" }
      nodes:
        - id: "lambda_root_grp"
          label: "Root Group Lambda"
          parent: "grp_root"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", category: "compute", slug: "aws-lambda" }
        - id: "lambda_reg_grp"
          label: "Reg Group Lambda"
          parent: "grp_reg_inner"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", category: "compute", slug: "aws-lambda" }
        - id: "rds_pub_grp"
          label: "RDS Pub"
          parent: "grp_pub"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: "service", category: "databases", slug: "amazon-rds" }
        - id: "rds_priv_grp"
          label: "RDS Priv"
          parent: "grp_priv"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: "service", category: "databases", slug: "amazon-rds" }
"#;
    let doc = parse_yaml(yaml)?;
    let ctx = PageContext::build(&doc.pages[0]);

    // Direct ancestor transparency checks
    assert_eq!(ctx.effective_parent_kind(Some("grp_root")), "root");
    assert_eq!(ctx.effective_aws_scope(Some("grp_root")), None);
    assert_eq!(ctx.effective_parent_kind(Some("grp_reg_inner")), "region");
    assert_eq!(
        ctx.effective_aws_scope(Some("grp_reg_inner")),
        Some(AwsScope::Regional)
    );
    assert_eq!(
        ctx.enclosing_region_container(Some("grp_priv"))
            .map(|c| c.id.as_str()),
        Some("reg")
    );
    assert_eq!(ctx.enclosing_vpc_id(Some("grp_priv")), Some("vpc"));
    assert!(ctx.has_ancestor_kind(Some("grp_pub"), &ContainerKind::PublicSubnet));

    let report = validator.validate(&doc, ValidatorOptions::default());
    assert!(
        !report.has_errors(),
        "unexpected errors: {:?}",
        report.issues
    );

    // Only lambda_root_grp (inside root ComponentGroup) should trigger BP_ORPHAN_AWS_NODE.
    let orphans: Vec<_> = report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_ORPHAN_AWS_NODE)
        .collect();
    assert_eq!(orphans.len(), 1, "got: {orphans:?}");
    assert_eq!(orphans[0].path, "pages[0].topology.nodes[0].parent");

    // Only rds_pub_grp (inside ComponentGroup inside PublicSubnet) should trigger BP_PUBLIC_DATABASE.
    let pub_dbs: Vec<_> = report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_PUBLIC_DATABASE)
        .collect();
    assert_eq!(pub_dbs.len(), 1, "got: {pub_dbs:?}");
    assert_eq!(pub_dbs[0].path, "pages[0].topology.nodes[2].parent");
    Ok(())
}

#[test]
fn description_preservation_limit_and_typed_codes_are_exposed() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    assert_eq!(
        validator_codes::AMBIGUOUS_BOUNDARY,
        "VALIDATOR_AMBIGUOUS_BOUNDARY"
    );
    assert_eq!(
        validator_codes::DESCRIPTION_PRESERVATION_LIMIT,
        "VALIDATOR_DESCRIPTION_PRESERVATION_LIMIT"
    );
    assert_eq!(
        validator_codes::UNSUPPORTED_QUALITY_REPAIR,
        "VALIDATOR_UNSUPPORTED_QUALITY_REPAIR"
    );

    // 17 edges * 16 KiB = 272 KiB > MAX_AI_PAGE_DESCRIPTION_BYTES (256 KiB), still <= 1 MiB doc limit.
    let chunk = "a".repeat(MAX_EDGE_DESCRIPTION_BYTES);
    let mut edges = Vec::new();
    for i in 0..17 {
        edges.push(Edge {
            id: format!("e_{i}"),
            from: "n1".to_string(),
            to: "n2".to_string(),
            label: Some("Call".to_string()),
            description: Some(chunk.clone()),
            direction: EdgeDirection::OneWay,
            relation: None,
            style: None,
            iac_dependency: None,
            simulation_action: None,
        });
    }
    let doc = base_doc(
        vec!["logical".to_string()],
        Topology {
            containers: Vec::new(),
            nodes: vec![
                make_node("n1", NodeKind::System, "Caller", None, None),
                make_node("n2", NodeKind::System, "Callee", None, None),
            ],
            edges,
            annotations: Vec::new(),
        },
    );
    let total_bytes: usize = doc.pages[0]
        .topology
        .edges
        .iter()
        .filter_map(|e| e.description.as_deref())
        .map(str::len)
        .sum();
    assert!(total_bytes > MAX_AI_PAGE_DESCRIPTION_BYTES);
    let report = validator.validate(&doc, ValidatorOptions::default());
    assert!(!report.has_errors());
    assert!(report
        .warnings()
        .any(|w| w.code == validator_codes::DESCRIPTION_PRESERVATION_LIMIT));
    Ok(())
}

fn make_edge(
    id: &str,
    from: &str,
    to: &str,
    label: Option<&str>,
    description: Option<&str>,
    direction: EdgeDirection,
) -> Edge {
    Edge {
        id: id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        label: label.map(str::to_string),
        description: description.map(str::to_string),
        direction,
        relation: None,
        style: None,
        iac_dependency: None,
        simulation_action: None,
    }
}

#[test]
fn u3_mixed_external_container_warns_only_when_mixing_pure_sources_and_sinks() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    // 1. Positive: ExternalZone AND root Custom("generic_group") mixing pure source + sink both warn.
    let mixed_doc = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: vec![
                make_container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None),
                make_container(
                    "region_east",
                    ContainerKind::Region,
                    "US East",
                    Some("aws_cloud"),
                ),
                make_container(
                    "ext_mixed",
                    ContainerKind::ExternalZone,
                    "External / Human",
                    None,
                ),
                make_container(
                    "grp_mixed",
                    ContainerKind::Custom("generic_group".to_string()),
                    "Shared External Box",
                    None,
                ),
            ],
            nodes: vec![
                make_node(
                    "demo_lambda",
                    NodeKind::Service,
                    "Demo Lambda",
                    Some("region_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                make_node(
                    "orch_lambda",
                    NodeKind::Service,
                    "Orchestrator Lambda",
                    Some("region_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                make_node(
                    "test_caller",
                    NodeKind::Actor,
                    "Test Caller",
                    Some("ext_mixed"),
                    None,
                ),
                make_node(
                    "github_repo",
                    NodeKind::ExternalSystem,
                    "GitHub Repo",
                    Some("ext_mixed"),
                    None,
                ),
                make_node(
                    "cli_trigger",
                    NodeKind::Actor,
                    "CLI Trigger",
                    Some("grp_mixed"),
                    None,
                ),
                make_node(
                    "pager_sink",
                    NodeKind::ExternalSystem,
                    "Reviewer Sink",
                    Some("grp_mixed"),
                    None,
                ),
            ],
            edges: vec![
                make_edge(
                    "e_caller_demo",
                    "test_caller",
                    "demo_lambda",
                    Some("Invoke"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_orch_gh",
                    "orch_lambda",
                    "github_repo",
                    Some("Open PR"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_cli_orch",
                    "cli_trigger",
                    "orch_lambda",
                    Some("Run"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_orch_pager",
                    "orch_lambda",
                    "pager_sink",
                    Some("Notify"),
                    None,
                    EdgeDirection::OneWay,
                ),
            ],
            annotations: Vec::new(),
        },
    );

    let snapshot = mixed_doc.clone();
    let report = validator.validate(&mixed_doc, ValidatorOptions::default());
    assert_eq!(mixed_doc, snapshot);
    assert!(!report.has_errors());
    let mixed_warnings: Vec<_> = report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_MIXED_EXTERNAL_CONTAINER)
        .collect();
    assert_eq!(mixed_warnings.len(), 2, "got: {mixed_warnings:?}");
    for w in &mixed_warnings {
        assert_eq!(w.severity, Severity::Warning);
    }

    // 2. Negative: separated entry trigger group vs downstream sink group, plus bidirectional Users <-> AWS.
    let clean_doc = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: vec![
                make_container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None),
                make_container(
                    "region_east",
                    ContainerKind::Region,
                    "US East",
                    Some("aws_cloud"),
                ),
                make_container(
                    "ext_triggers",
                    ContainerKind::ExternalZone,
                    "Entry Triggers",
                    None,
                ),
                make_container(
                    "ext_sinks",
                    ContainerKind::ExternalZone,
                    "External / Human",
                    None,
                ),
                make_container(
                    "ext_bidi",
                    ContainerKind::ComponentGroup,
                    "Bidirectional Clients",
                    None,
                ),
                make_container(
                    "root_aws_grp",
                    ContainerKind::ComponentGroup,
                    "Hybrid AWS Group",
                    None,
                ),
            ],
            nodes: vec![
                make_node(
                    "demo_lambda",
                    NodeKind::Service,
                    "Demo Lambda",
                    Some("region_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                make_node(
                    "orch_lambda",
                    NodeKind::Service,
                    "Orchestrator Lambda",
                    Some("region_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                make_node(
                    "test_caller",
                    NodeKind::Actor,
                    "Test Caller",
                    Some("ext_triggers"),
                    None,
                ),
                make_node(
                    "github_repo",
                    NodeKind::ExternalSystem,
                    "GitHub Repo",
                    Some("ext_sinks"),
                    None,
                ),
                make_node(
                    "human_reviewer",
                    NodeKind::Actor,
                    "Human Reviewer",
                    Some("ext_sinks"),
                    None,
                ),
                make_node(
                    "bidi_users",
                    NodeKind::Actor,
                    "Users",
                    Some("ext_bidi"),
                    None,
                ),
                make_node(
                    "audit_sink",
                    NodeKind::ExternalSystem,
                    "Audit Sink",
                    Some("ext_bidi"),
                    None,
                ),
                make_node(
                    "idle_actor",
                    NodeKind::Actor,
                    "Idle Observer",
                    Some("ext_sinks"),
                    None,
                ),
                make_node(
                    "sqs_in_grp",
                    NodeKind::Service,
                    "SQS Queue",
                    Some("root_aws_grp"),
                    Some(aws_service_ref(
                        "application-integration",
                        "amazon-simple-queue-service",
                    )),
                ),
            ],
            edges: vec![
                make_edge(
                    "e_caller_demo",
                    "test_caller",
                    "demo_lambda",
                    Some("Invoke"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_orch_gh",
                    "orch_lambda",
                    "github_repo",
                    Some("Open PR"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_gh_rev",
                    "github_repo",
                    "human_reviewer",
                    Some("Manual review"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_users_bidi",
                    "bidi_users",
                    "demo_lambda",
                    Some("HTTPS"),
                    None,
                    EdgeDirection::Bidirectional,
                ),
                make_edge(
                    "e_orch_audit",
                    "orch_lambda",
                    "audit_sink",
                    Some("Export"),
                    None,
                    EdgeDirection::OneWay,
                ),
            ],
            annotations: Vec::new(),
        },
    );
    let clean_report = validator.validate(&clean_doc, ValidatorOptions::default());
    assert!(!clean_report.has_errors());
    assert_eq!(
        clean_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_MIXED_EXTERNAL_CONTAINER)
            .count(),
        0,
        "separated groups and bidirectional actor must not trigger BP_MIXED_EXTERNAL_CONTAINER: {:?}",
        clean_report.issues
    );
    Ok(())
}

#[test]
fn u3_cw_logs_to_alarm_and_plural_iam_warnings_have_precise_positive_and_negative_cases(
) -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    // 1. Positive: CW Logs -> CW Alarm without filter AND plural IAM Roles -> 1 of 2 Lambdas.
    let defective_doc = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: vec![
                make_container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None),
                make_container(
                    "region_east",
                    ContainerKind::Region,
                    "US East",
                    Some("aws_cloud"),
                ),
            ],
            nodes: vec![
                make_node(
                    "demo_lambda",
                    NodeKind::Service,
                    "Demo Lambda",
                    Some("region_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                make_node(
                    "orch_lambda",
                    NodeKind::Service,
                    "Orchestrator Lambda",
                    Some("region_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                make_node(
                    "cw_logs",
                    NodeKind::Service,
                    "CloudWatch Logs",
                    Some("region_east"),
                    Some(aws_service_ref("management-tools", "amazon-cloudwatch")),
                ),
                make_node(
                    "cw_alarm",
                    NodeKind::Service,
                    "CloudWatch Alarm",
                    Some("region_east"),
                    Some(aws_service_ref("management-tools", "amazon-cloudwatch")),
                ),
                make_node(
                    "iam_roles",
                    NodeKind::Service,
                    "IAM Roles",
                    Some("aws_cloud"),
                    Some(aws_service_ref(
                        "security-identity",
                        "aws-identity-and-access-management",
                    )),
                ),
            ],
            edges: vec![
                make_edge(
                    "e_demo_logs",
                    "demo_lambda",
                    "cw_logs",
                    Some("Emit logs"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_logs_alarm",
                    "cw_logs",
                    "cw_alarm",
                    Some("Error telemetry"),
                    Some("Forwards raw log stream directly to alarm"),
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_iam_orch",
                    "iam_roles",
                    "orch_lambda",
                    Some("Execution role"),
                    None,
                    EdgeDirection::OneWay,
                ),
            ],
            annotations: Vec::new(),
        },
    );

    let report = validator.validate(&defective_doc, ValidatorOptions::default());
    assert!(
        !report.has_errors(),
        "warnings must not block: {:?}",
        report.issues
    );
    assert_eq!(
        report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_CW_LOGS_TO_ALARM_WITHOUT_FILTER)
            .count(),
        1
    );
    assert_eq!(
        report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_PLURAL_IAM_SINGLE_TARGET)
            .count(),
        1
    );

    // 2. Negative: Metric Filter mentioned on Logs -> Alarm edge, EventBridge rule with Alarm subtitle,
    //    and IAM Roles connected to BOTH Lambdas.
    let mut eb_rule = make_node(
        "eb_rule",
        NodeKind::Service,
        "EventBridge Rule",
        Some("region_east"),
        Some(aws_service_ref(
            "application-integration",
            "amazon-eventbridge",
        )),
    );
    eb_rule.subtitle = Some("Alarm state rule".to_string());

    let fixed_doc = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: defective_doc.pages[0].topology.containers.clone(),
            nodes: vec![
                defective_doc.pages[0].topology.nodes[0].clone(),
                defective_doc.pages[0].topology.nodes[1].clone(),
                defective_doc.pages[0].topology.nodes[2].clone(),
                defective_doc.pages[0].topology.nodes[3].clone(),
                defective_doc.pages[0].topology.nodes[4].clone(),
                eb_rule,
            ],
            edges: vec![
                make_edge(
                    "e_demo_logs",
                    "demo_lambda",
                    "cw_logs",
                    Some("Emit logs"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_logs_alarm_filtered",
                    "cw_logs",
                    "cw_alarm",
                    Some("Metric Filter ALARM"),
                    Some("CloudWatch Metric Filter triggers alarm on error pattern"),
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_logs_eb",
                    "cw_logs",
                    "eb_rule",
                    Some("Rule match"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_iam_demo",
                    "iam_roles",
                    "demo_lambda",
                    Some("Demo role"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_iam_orch",
                    "iam_roles",
                    "orch_lambda",
                    Some("Orch role"),
                    None,
                    EdgeDirection::OneWay,
                ),
            ],
            annotations: Vec::new(),
        },
    );
    let fixed_report = validator.validate(&fixed_doc, ValidatorOptions::default());
    assert!(!fixed_report.has_errors());
    assert_eq!(
        fixed_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_CW_LOGS_TO_ALARM_WITHOUT_FILTER)
            .count(),
        0,
        "metric filter and EventBridge exclusion must prevent false positives: {:?}",
        fixed_report.issues
    );
    assert_eq!(
        fixed_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_PLURAL_IAM_SINGLE_TARGET)
            .count(),
        0,
        "IAM Roles connected to both Lambdas must not warn: {:?}",
        fixed_report.issues
    );

    // 3. Negative: singular "IAM Role" (2 Lambdas) and plural "IAM Roles" (only 1 compute node),
    //    plus "subscription filter" / "log filter" wording on Logs -> Alarm.
    let singular_iam_doc = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: defective_doc.pages[0].topology.containers.clone(),
            nodes: vec![
                defective_doc.pages[0].topology.nodes[0].clone(),
                defective_doc.pages[0].topology.nodes[1].clone(),
                defective_doc.pages[0].topology.nodes[2].clone(),
                defective_doc.pages[0].topology.nodes[3].clone(),
                make_node(
                    "iam_single",
                    NodeKind::Service,
                    "IAM Role",
                    Some("aws_cloud"),
                    Some(aws_service_ref(
                        "security-identity",
                        "aws-identity-and-access-management",
                    )),
                ),
            ],
            edges: vec![
                make_edge(
                    "e_logs_sub",
                    "cw_logs",
                    "cw_alarm",
                    Some("Subscription Filter"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_iam_orch",
                    "iam_single",
                    "orch_lambda",
                    Some("Execution role"),
                    None,
                    EdgeDirection::OneWay,
                ),
            ],
            annotations: Vec::new(),
        },
    );
    let singular_report = validator.validate(&singular_iam_doc, ValidatorOptions::default());
    assert!(!singular_report.has_errors());
    assert_eq!(
        singular_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_CW_LOGS_TO_ALARM_WITHOUT_FILTER)
            .count(),
        0
    );
    assert_eq!(
        singular_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_PLURAL_IAM_SINGLE_TARGET)
            .count(),
        0
    );

    let single_compute_doc = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: defective_doc.pages[0].topology.containers.clone(),
            nodes: vec![
                defective_doc.pages[0].topology.nodes[0].clone(),
                defective_doc.pages[0].topology.nodes[4].clone(),
            ],
            edges: vec![make_edge(
                "e_iam_demo",
                "iam_roles",
                "demo_lambda",
                Some("Role"),
                None,
                EdgeDirection::OneWay,
            )],
            annotations: Vec::new(),
        },
    );
    let single_compute_report =
        validator.validate(&single_compute_doc, ValidatorOptions::default());
    assert!(!single_compute_report.has_errors());
    assert_eq!(
        single_compute_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_PLURAL_IAM_SINGLE_TARGET)
            .count(),
        0
    );
    Ok(())
}

#[test]
fn u7_orchestrator_missing_evidence_read_positive_and_negative_cases() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    // 1. Positive: Orchestrator Lambda write-only ("Audit logs") to CloudWatch Logs
    //    AND write-only ("Branch + commit + PR") to GitHub Repository -> emits 2 warnings.
    let positive_doc = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: vec![
                make_container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None),
                make_container(
                    "region_east",
                    ContainerKind::Region,
                    "US East",
                    Some("aws_cloud"),
                ),
            ],
            nodes: vec![
                make_node(
                    "orch_lambda",
                    NodeKind::Service,
                    "Orchestrator Lambda",
                    Some("region_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                make_node(
                    "cw_logs",
                    NodeKind::Service,
                    "CloudWatch Logs",
                    Some("region_east"),
                    Some(aws_service_ref("management-tools", "amazon-cloudwatch")),
                ),
                make_node(
                    "github_repo",
                    NodeKind::ExternalSystem,
                    "GitHub Repository",
                    None,
                    None,
                ),
                make_node(
                    "bedrock",
                    NodeKind::Service,
                    "Amazon Bedrock",
                    Some("region_east"),
                    None,
                ),
            ],
            edges: vec![
                make_edge(
                    "e_orch_logs",
                    "orch_lambda",
                    "cw_logs",
                    Some("Audit logs"),
                    Some("Writes remediation correlation_id audit events"),
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_orch_gh",
                    "orch_lambda",
                    "github_repo",
                    Some("Branch + commit + PR"),
                    Some("Creates branch and opens pull request for review"),
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_orch_bedrock",
                    "orch_lambda",
                    "bedrock",
                    Some("Converse API"),
                    None,
                    EdgeDirection::OneWay,
                ),
            ],
            annotations: Vec::new(),
        },
    );
    let pos_snapshot = positive_doc.clone();
    let pos_report = validator.validate(&positive_doc, ValidatorOptions::default());
    assert_eq!(positive_doc, pos_snapshot, "validator must never mutate");
    assert!(
        !pos_report.has_errors(),
        "evidence-read warnings must never block: {:?}",
        pos_report.issues
    );
    let pos_warnings: Vec<_> = pos_report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ)
        .collect();
    assert_eq!(pos_warnings.len(), 2, "got: {pos_warnings:?}");
    assert!(pos_warnings.iter().all(|w| w.severity == Severity::Warning));
    assert!(pos_warnings
        .iter()
        .any(|w| w.message.contains("cw_logs") && w.message.contains("CloudWatch Logs")));
    assert!(pos_warnings
        .iter()
        .any(|w| w.message.contains("github_repo") && w.message.contains("external repository")));

    // 2. Negative: EdgeDirection::Bidirectional -> 0 warnings.
    let mut bidi_doc = positive_doc.clone();
    bidi_doc.pages[0].topology.edges[0].direction = EdgeDirection::Bidirectional;
    bidi_doc.pages[0].topology.edges[1].direction = EdgeDirection::Bidirectional;
    let bidi_report = validator.validate(&bidi_doc, ValidatorOptions::default());
    assert_eq!(
        bidi_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ)
            .count(),
        0,
        "bidirectional edges must satisfy evidence-read check: {:?}",
        bidi_report.issues
    );

    // 3. Negative: Paired read + write AND combined label ("Read allowlist + Branch/commit/PR") -> 0 warnings.
    let mut paired_doc = positive_doc.clone();
    paired_doc.pages[0].topology.edges[1].label =
        Some("Read allowlist + Branch/commit/PR".to_string());
    paired_doc.pages[0].topology.edges.push(make_edge(
        "e_logs_read",
        "cw_logs",
        "orch_lambda",
        Some("FilterLogEvents"),
        None,
        EdgeDirection::OneWay,
    ));
    let paired_report = validator.validate(&paired_doc, ValidatorOptions::default());
    assert_eq!(
        paired_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ)
            .count(),
        0,
        "paired read + write and combined allowlist label must not warn: {:?}",
        paired_report.issues
    );

    // Also verify separate paired OneWay edges (orch -> repo "Read allowlist", orch -> repo "Open PR") -> 0 warnings.
    let mut separate_paired_doc = positive_doc.clone();
    separate_paired_doc.pages[0].topology.edges[0].label =
        Some("Read & write audit logs".to_string());
    separate_paired_doc.pages[0].topology.edges.push(make_edge(
        "e_orch_gh_read",
        "orch_lambda",
        "github_repo",
        Some("Read allowlist"),
        None,
        EdgeDirection::OneWay,
    ));
    let separate_paired_report =
        validator.validate(&separate_paired_doc, ValidatorOptions::default());
    assert_eq!(
        separate_paired_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ)
            .count(),
        0
    );

    // 4. Negative: Plain "Demo Lambda" writing "Runtime logs" AND Actor/ExternalSystem "Incident Collector" -> 0 warnings.
    let negative_roles_doc = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: vec![
                make_container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None),
                make_container(
                    "region_east",
                    ContainerKind::Region,
                    "US East",
                    Some("aws_cloud"),
                ),
            ],
            nodes: vec![
                make_node(
                    "demo_lambda",
                    NodeKind::Service,
                    "Demo Lambda",
                    Some("region_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                make_node(
                    "actor_collector",
                    NodeKind::Actor,
                    "Incident Collector",
                    None,
                    None,
                ),
                make_node(
                    "ext_collector",
                    NodeKind::ExternalSystem,
                    "Incident Collector",
                    None,
                    None,
                ),
                make_node(
                    "cw_logs",
                    NodeKind::Service,
                    "CloudWatch Logs",
                    Some("region_east"),
                    Some(aws_service_ref("management-tools", "amazon-cloudwatch")),
                ),
                make_node(
                    "github_repo",
                    NodeKind::ExternalSystem,
                    "GitHub Repository",
                    None,
                    None,
                ),
            ],
            edges: vec![
                make_edge(
                    "e_demo_logs",
                    "demo_lambda",
                    "cw_logs",
                    Some("Runtime logs"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_actor_logs",
                    "actor_collector",
                    "cw_logs",
                    Some("Audit logs"),
                    None,
                    EdgeDirection::OneWay,
                ),
                make_edge(
                    "e_ext_gh",
                    "ext_collector",
                    "github_repo",
                    Some("Branch + commit + PR"),
                    None,
                    EdgeDirection::OneWay,
                ),
            ],
            annotations: Vec::new(),
        },
    );
    let neg_roles_report = validator.validate(&negative_roles_doc, ValidatorOptions::default());
    assert!(!neg_roles_report.has_errors());
    assert_eq!(
        neg_roles_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ)
            .count(),
        0,
        "Demo Lambda and non-Service Incident Collector nodes must not warn: {:?}",
        neg_roles_report.issues
    );

    // 5. Negative: Logical profile runs cleanly without panicking.
    let logical_doc = base_doc(
        vec!["logical".to_string()],
        Topology {
            containers: vec![make_container(
                "sys_box",
                ContainerKind::ComponentGroup,
                "Logical Components",
                None,
            )],
            nodes: vec![
                make_node(
                    "svc_api",
                    NodeKind::Service,
                    "API Gateway",
                    Some("sys_box"),
                    None,
                ),
                make_node("ext_client", NodeKind::Actor, "Client", None, None),
            ],
            edges: vec![make_edge(
                "e_client_api",
                "ext_client",
                "svc_api",
                Some("HTTPS"),
                None,
                EdgeDirection::OneWay,
            )],
            annotations: Vec::new(),
        },
    );
    let logical_report = validator.validate(&logical_doc, ValidatorOptions::default());
    assert!(!logical_report.has_errors());
    assert_eq!(
        logical_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ)
            .count(),
        0
    );
    Ok(())
}
