use std::collections::BTreeMap;

use p2a_catalog::{
    compute_catalog_content_hash, AwsServiceDescriptor, CatalogRegistry, FallbackIconRole,
    ServiceRole, SimulationProfileDefaults,
};
use p2a_schema::layout::ThemePreset;
use p2a_schema::{
    CatalogEntryKind, CatalogRef, ContainerKind, Node, NodeIacSlot, NodeKind, AWS_CATALOG_ID,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn make_node(id: &str, kind: NodeKind, label: &str, slug: Option<&str>) -> Node {
    Node {
        id: id.to_string(),
        kind,
        label: label.to_string(),
        subtitle: None,
        parent: None,
        catalog_ref: slug.map(|s| CatalogRef {
            catalog_id: AWS_CATALOG_ID.to_string(),
            entry_id: format!("service:test:{s}"),
            kind: CatalogEntryKind::Service,
            category: None,
            slug: s.to_string(),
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
    }
}

#[test]
fn descriptors_classify_services_subresources_and_cloud_mappings() -> TestResult {
    let reg = CatalogRegistry::from_embedded()?;

    let rds = make_node("db", NodeKind::Service, "Primary DB", Some("amazon-rds"));
    assert!(reg.is_database_node(&rds));
    assert!(reg.is_relational_database_node(&rds));
    assert!(reg.is_stateful_node(&rds));
    assert!(!reg.is_compute_node(&rds));

    let ec2 = make_node("web", NodeKind::Service, "App Host", Some("amazon-ec2"));
    assert!(reg.is_compute_node(&ec2));
    assert!(reg.node_has_classification(&ec2, "compute_caller"));

    let mut perm = make_node(
        "perm",
        NodeKind::Resource,
        "Invoke Permission",
        Some("aws-lambda-permission"),
    );
    perm.iac = Some(NodeIacSlot {
        resource_type: Some("aws_lambda_permission".to_string()),
        resource_name: Some("allow_apigw".to_string()),
        custom_args: BTreeMap::new(),
    });
    assert!(!reg.node_has_classification(&perm, "lambda_function"));

    let cw_logs = make_node(
        "logs",
        NodeKind::Service,
        "CloudWatch Log Group",
        Some("amazon-cloudwatch"),
    );
    assert!(reg.is_logging_node(&cw_logs));

    let nat = make_node("nat", NodeKind::Service, "NAT", Some("nat-gateway"));
    assert!(reg.is_private_egress_node(&nat));

    let cloud_rds = reg
        .resolve_cloud_resource_kind("rds", "db_instance")
        .ok_or("missing rds cloud mapping")?;
    assert_eq!(cloud_rds.entry_id, "service:databases:amazon-rds");
    assert_eq!(cloud_rds.node_kind, NodeKind::Database);

    let cloud_alb = reg
        .resolve_cloud_resource_by_kind("alb")
        .ok_or("missing alb cloud mapping")?;
    assert!(cloud_alb.entry_id.contains("application-load-balancer"));
    Ok(())
}

#[test]
fn container_group_assets_and_fallback_roles_are_declarative() -> TestResult {
    let reg = CatalogRegistry::from_embedded()?;

    let light_cloud =
        reg.resolve_container_group_assets(&ContainerKind::AwsCloud, ThemePreset::AwsOfficial);
    let dark_cloud =
        reg.resolve_container_group_assets(&ContainerKind::AwsCloud, ThemePreset::Dark);
    assert!(!light_cloud.is_empty());
    assert!(!dark_cloud.is_empty());
    assert_ne!(light_cloud[0], dark_cloud[0]);

    let pub_sub =
        reg.resolve_container_group_assets(&ContainerKind::PublicSubnet, ThemePreset::AwsOfficial);
    assert!(pub_sub.iter().any(|p| p.contains("public-subnet")));

    let mut reviewer = make_node("rev", NodeKind::ExternalSystem, "Code Reviewer", None);
    reviewer.subtitle = Some("Human".to_string());
    assert_eq!(
        reg.classify_node_fallback_role(&reviewer),
        FallbackIconRole::Actor
    );

    let repo = make_node("git", NodeKind::ExternalSystem, "GitHub Repo", None);
    assert_eq!(
        reg.classify_node_fallback_role(&repo),
        FallbackIconRole::Code
    );

    let aws_svc = make_node(
        "svc",
        NodeKind::Service,
        "AWS CodeCommit",
        Some("aws-codecommit"),
    );
    assert_eq!(
        reg.classify_node_fallback_role(&aws_svc),
        FallbackIconRole::Badge
    );

    assert!(reg.is_non_aws_external_tool("GitLab"));
    assert!(reg.is_non_aws_external_tool("GitHub Repo"));
    assert!(!reg.is_non_aws_external_tool("Amazon S3"));
    Ok(())
}

#[test]
fn register_custom_descriptor_extends_catalog_without_core_edits() -> TestResult {
    let mut reg = CatalogRegistry::from_embedded()?;
    let custom = AwsServiceDescriptor {
        id: "amazon-q-developer".to_string(),
        entry_id: Some("service:machine-learning:amazon-q-developer".to_string()),
        slug: "amazon-q-developer".to_string(),
        aliases: vec!["q-dev".to_string()],
        service_role: ServiceRole::AiMl,
        is_compute: true,
        default_simulation_profile: Some(SimulationProfileDefaults {
            latency_ms: Some(42.0),
            cold_start_enabled: Some(false),
            concurrency_limit: Some(120),
            requests_per_second: Some(900.0),
            ..Default::default()
        }),
        pricing_service_code: Some("AmazonQ".to_string()),
        default_tf_type: Some("aws_qbusiness_application".to_string()),
        default_cfn_type: Some("AWS::QBusiness::Application".to_string()),
        iac_types: vec![
            "aws_qbusiness_application".to_string(),
            "AWS::QBusiness::Application".to_string(),
        ],
        classification_tags: vec!["genai".to_string(), "custom_q".to_string()],
        ..Default::default()
    };
    reg.register_descriptor(custom);

    let custom_node = make_node(
        "q1",
        NodeKind::Service,
        "Custom Q",
        Some("amazon-q-developer"),
    );
    assert!(reg.node_has_classification(&custom_node, "custom_q"));
    assert_eq!(
        reg.default_simulation_profile_for_node(&custom_node)
            .and_then(|p| p.requests_per_second),
        Some(900.0)
    );
    assert_eq!(
        reg.descriptor("q-dev")
            .and_then(|d| d.pricing_service_code.as_deref()),
        Some("AmazonQ")
    );

    let digest_a = compute_catalog_content_hash(reg.catalog(), &BTreeMap::new())?;
    let digest_b = compute_catalog_content_hash(reg.catalog(), &BTreeMap::new())?;
    assert_eq!(digest_a, digest_b);
    assert!(digest_a.starts_with("sha256:"));
    assert_eq!(digest_a.len(), 71);
    Ok(())
}
