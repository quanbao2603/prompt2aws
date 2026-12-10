use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::{
    ArchitectureDocument, ArchitecturePage, CatalogEntryKind, CatalogRef, Container, ContainerKind,
    DocumentMeta, Edge, EdgeDirection, FlowDirection, Node, NodeKind, Topology,
    CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};
use p2a_validator::{validator_codes, ArchitectureValidator, ValidatorOptions};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn base_doc(profiles: Vec<String>, topology: Topology) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "iam_hygiene_test_doc".to_string(),
            title: "IAM Hygiene Test".to_string(),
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
    subtitle: Option<&str>,
    parent: Option<&str>,
    catalog_ref: Option<CatalogRef>,
) -> Node {
    Node {
        id: id.to_string(),
        kind,
        label: label.to_string(),
        subtitle: subtitle.map(str::to_string),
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

fn make_edge(
    id: &str,
    from: &str,
    to: &str,
    label: Option<&str>,
    description: Option<&str>,
) -> Edge {
    Edge {
        id: id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        label: label.map(str::to_string),
        description: description.map(str::to_string),
        direction: EdgeDirection::OneWay,
        relation: None,
        style: None,
        iac_dependency: None,
        simulation_action: None,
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
fn iam_direct_to_target_and_singular_multi_compute_positive_cases() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    let doc = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: vec![
                make_container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None),
                make_container(
                    "aws_account",
                    ContainerKind::AwsAccount,
                    "AWS Account",
                    Some("aws_cloud"),
                ),
                make_container(
                    "region_east",
                    ContainerKind::Region,
                    "Primary Region",
                    Some("aws_account"),
                ),
            ],
            nodes: vec![
                make_node(
                    "lambda_role",
                    NodeKind::Service,
                    "Lambda Execution Role",
                    Some("Execution role"),
                    Some("aws_account"),
                    Some(aws_service_ref(
                        "security-identity",
                        "aws-identity-and-access-management",
                    )),
                ),
                make_node(
                    "demo_lambda",
                    NodeKind::Service,
                    "Demo Lambda",
                    Some("Intentional fault"),
                    Some("region_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                make_node(
                    "orch_lambda",
                    NodeKind::Service,
                    "Orchestrator Lambda",
                    Some("Evidence + patch"),
                    Some("region_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                make_node(
                    "bedrock",
                    NodeKind::Service,
                    "Amazon Bedrock",
                    Some("Amazon Ergo"),
                    Some("region_east"),
                    None,
                ),
                make_node(
                    "ssm_param",
                    NodeKind::Service,
                    "SSM Parameter Store",
                    Some("SecureString token"),
                    Some("region_east"),
                    Some(aws_service_ref("management-tools", "aws-systems-manager")),
                ),
                make_node(
                    "cw_logs_orch",
                    NodeKind::Service,
                    "CloudWatch Logs (Orch)",
                    Some("Audit logs"),
                    Some("region_east"),
                    Some(aws_service_ref("management-tools", "amazon-cloudwatch")),
                ),
                make_node(
                    "cw_logs_demo",
                    NodeKind::Service,
                    "CloudWatch Logs (Demo)",
                    Some("Demo logs"),
                    Some("region_east"),
                    Some(aws_service_ref("management-tools", "amazon-cloudwatch")),
                ),
            ],
            edges: vec![
                make_edge(
                    "e_role_demo",
                    "lambda_role",
                    "demo_lambda",
                    Some("Execution role"),
                    None,
                ),
                make_edge(
                    "e_role_orch",
                    "lambda_role",
                    "orch_lambda",
                    Some("Execution role"),
                    None,
                ),
                make_edge(
                    "e_role_bedrock",
                    "lambda_role",
                    "bedrock",
                    Some("bedrock:InvokeModel"),
                    None,
                ),
                make_edge(
                    "e_role_ssm",
                    "lambda_role",
                    "ssm_param",
                    Some("ssm:GetParameter"),
                    None,
                ),
                make_edge(
                    "e_role_logs_orch",
                    "lambda_role",
                    "cw_logs_orch",
                    Some("logs:PutLogEvents"),
                    None,
                ),
                make_edge(
                    "e_role_logs_demo",
                    "lambda_role",
                    "cw_logs_demo",
                    Some("logs:GetLogEvents"),
                    None,
                ),
            ],
            annotations: Vec::new(),
        },
    );

    let report = validator.validate(&doc, ValidatorOptions::default());
    assert!(
        !report.has_errors(),
        "unexpected errors: {:?}",
        report.issues
    );

    let direct_warnings: Vec<_> = report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_IAM_DIRECT_TO_TARGET_SERVICE)
        .collect();
    assert_eq!(
        direct_warnings.len(),
        4,
        "expected 4 BP_IAM_DIRECT_TO_TARGET_SERVICE warnings, got: {:?}",
        direct_warnings
    );

    let singular_warnings: Vec<_> = report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_SINGULAR_IAM_MULTI_COMPUTE)
        .collect();
    assert_eq!(
        singular_warnings.len(),
        1,
        "expected 1 BP_SINGULAR_IAM_MULTI_COMPUTE warning, got: {:?}",
        singular_warnings
    );

    Ok(())
}

#[test]
fn iam_hygiene_negative_cases_never_false_positive() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    // 1. Plural IAM Roles wired only to compute, plus IAM action names documented in runtime edge.description.
    let plural_clean = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: vec![
                make_container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None),
                make_container(
                    "aws_account",
                    ContainerKind::AwsAccount,
                    "AWS Account",
                    Some("aws_cloud"),
                ),
                make_container(
                    "region_east",
                    ContainerKind::Region,
                    "Primary Region",
                    Some("aws_account"),
                ),
            ],
            nodes: vec![
                make_node(
                    "iam_roles",
                    NodeKind::Service,
                    "IAM Roles",
                    Some("2 Least-Privilege Roles"),
                    Some("aws_account"),
                    Some(aws_service_ref(
                        "security-identity",
                        "aws-identity-and-access-management",
                    )),
                ),
                make_node(
                    "demo_lambda",
                    NodeKind::Service,
                    "Demo Lambda",
                    None,
                    Some("region_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                make_node(
                    "orch_lambda",
                    NodeKind::Service,
                    "Orchestrator Lambda",
                    None,
                    Some("region_east"),
                    Some(aws_service_ref("compute", "aws-lambda")),
                ),
                make_node(
                    "bedrock",
                    NodeKind::Service,
                    "Amazon Bedrock",
                    None,
                    Some("region_east"),
                    None,
                ),
                make_node(
                    "eb_rule",
                    NodeKind::Service,
                    "EventBridge Rule",
                    Some("Alarm = ALARM"),
                    Some("region_east"),
                    Some(aws_service_ref(
                        "application-integration",
                        "amazon-eventbridge",
                    )),
                ),
                make_node(
                    "sso",
                    NodeKind::Service,
                    "IAM Identity Center",
                    None,
                    Some("aws_account"),
                    Some(aws_service_ref(
                        "security-identity",
                        "aws-iam-identity-center",
                    )),
                ),
            ],
            edges: vec![
                make_edge(
                    "e_iam_demo",
                    "iam_roles",
                    "demo_lambda",
                    Some("Demo Lambda Role"),
                    None,
                ),
                make_edge(
                    "e_iam_orch",
                    "iam_roles",
                    "orch_lambda",
                    Some("Orchestrator Role"),
                    None,
                ),
                make_edge(
                    "e_iam_eb",
                    "iam_roles",
                    "eb_rule",
                    Some("EventBridge role"),
                    None,
                ),
                make_edge(
                    "e_sso_orch",
                    "sso",
                    "orch_lambda",
                    Some("Federated operator"),
                    None,
                ),
                make_edge(
                    "e_orch_bedrock",
                    "orch_lambda",
                    "bedrock",
                    Some("Structured prompt"),
                    Some("Bedrock Converse API; IAM bedrock:InvokeModel"),
                ),
            ],
            annotations: Vec::new(),
        },
    );

    let report = validator.validate(&plural_clean, ValidatorOptions::default());
    assert!(
        !report.has_errors(),
        "unexpected errors: {:?}",
        report.issues
    );
    assert_eq!(
        report
            .warnings()
            .filter(|w| matches!(
                w.code.as_str(),
                validator_codes::BP_IAM_DIRECT_TO_TARGET_SERVICE
                    | validator_codes::BP_SINGULAR_IAM_MULTI_COMPUTE
                    | validator_codes::BP_PLURAL_IAM_SINGLE_TARGET
            ))
            .count(),
        0,
        "clean plural IAM + EventBridge + SSO must emit 0 IAM hygiene warnings: {:?}",
        report.issues
    );

    // 2. Two split least-privilege IAM roles (1 per compute workload).
    let split_roles = base_doc(
        vec!["aws".to_string()],
        Topology {
            containers: plural_clean.pages[0].topology.containers.clone(),
            nodes: vec![
                make_node(
                    "demo_role",
                    NodeKind::Service,
                    "Demo Lambda Role",
                    None,
                    Some("aws_account"),
                    Some(aws_service_ref(
                        "security-identity",
                        "aws-identity-and-access-management",
                    )),
                ),
                make_node(
                    "orch_role",
                    NodeKind::Service,
                    "Orchestrator Role",
                    None,
                    Some("aws_account"),
                    Some(aws_service_ref(
                        "security-identity",
                        "aws-identity-and-access-management",
                    )),
                ),
                plural_clean.pages[0].topology.nodes[1].clone(),
                plural_clean.pages[0].topology.nodes[2].clone(),
            ],
            edges: vec![
                make_edge(
                    "e_1",
                    "demo_role",
                    "demo_lambda",
                    Some("Execution role"),
                    None,
                ),
                make_edge(
                    "e_2",
                    "orch_role",
                    "orch_lambda",
                    Some("Execution role"),
                    None,
                ),
            ],
            annotations: Vec::new(),
        },
    );
    let split_report = validator.validate(&split_roles, ValidatorOptions::default());
    assert!(!split_report.has_errors());
    assert_eq!(
        split_report
            .warnings()
            .filter(|w| matches!(
                w.code.as_str(),
                validator_codes::BP_IAM_DIRECT_TO_TARGET_SERVICE
                    | validator_codes::BP_SINGULAR_IAM_MULTI_COMPUTE
                    | validator_codes::BP_PLURAL_IAM_SINGLE_TARGET
            ))
            .count(),
        0,
        "split per-workload roles must emit 0 IAM hygiene warnings: {:?}",
        split_report.issues
    );

    // 3. Non-AWS logical page never runs AWS IAM checks.
    let logical_doc = base_doc(
        Vec::new(),
        Topology {
            containers: Vec::new(),
            nodes: vec![
                make_node(
                    "role",
                    NodeKind::Service,
                    "IAM Execution Role",
                    None,
                    None,
                    None,
                ),
                make_node("svc_a", NodeKind::Service, "Lambda A", None, None, None),
                make_node("svc_b", NodeKind::Service, "Lambda B", None, None, None),
            ],
            edges: vec![
                make_edge("e_a", "role", "svc_a", Some("Assume"), None),
                make_edge("e_b", "role", "svc_b", Some("Assume"), None),
            ],
            annotations: Vec::new(),
        },
    );
    let logical_report = validator.validate(&logical_doc, ValidatorOptions::default());
    assert_eq!(
        logical_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_SINGULAR_IAM_MULTI_COMPUTE)
            .count(),
        0
    );

    Ok(())
}
