use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::{
    ArchitectureDocument, ArchitecturePage, CatalogEntryKind, CatalogRef, Container, ContainerKind,
    DocumentMeta, Edge, EdgeDirection, FlowDirection, Node, NodeKind, Severity, Topology,
    AWS_CATALOG_ID, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};
use p2a_validator::{validator_codes, ArchitectureValidator, ValidatorOptions};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn make_doc(topology: Topology) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "trust_boundary_test".to_string(),
            title: "Trust Boundary & Edge Attribution Tests".to_string(),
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
            profiles: vec!["aws".to_string()],
            topology,
            layout_overrides: LayoutOverrides::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    }
}

fn container(id: &str, kind: ContainerKind, label: &str, parent: Option<&str>) -> Container {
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

fn node(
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

fn aws_svc(category: &str, slug: &str) -> CatalogRef {
    CatalogRef {
        catalog_id: AWS_CATALOG_ID.to_string(),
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

fn users_ref() -> CatalogRef {
    CatalogRef {
        catalog_id: AWS_CATALOG_ID.to_string(),
        entry_id: "resource:general-icons:users".to_string(),
        kind: CatalogEntryKind::Resource,
        category: Some("general-icons".to_string()),
        slug: "users".to_string(),
        asset: None,
        service_entry_id: None,
        aliases: Vec::new(),
        catalog_content_hash: None,
    }
}

fn edge(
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
fn external_nodes_inside_aws_boundaries_emit_non_blocking_warning_while_outside_nodes_pass(
) -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    // Violating: external/actor nodes nested across AwsCloud, AwsAccount, Region (via group),
    // Vpc, and PrivateSubnet.
    let bad_doc = make_doc(Topology {
        containers: vec![
            container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None),
            container(
                "aws_acct",
                ContainerKind::AwsAccount,
                "Prod Account",
                Some("aws_cloud"),
            ),
            container(
                "reg_east",
                ContainerKind::Region,
                "us-east-1",
                Some("aws_acct"),
            ),
            container(
                "reg_grp",
                ContainerKind::ComponentGroup,
                "Serverless Group",
                Some("reg_east"),
            ),
            container("vpc_main", ContainerKind::Vpc, "Main VPC", Some("reg_east")),
            container(
                "priv_sub",
                ContainerKind::PrivateSubnet,
                "Private Subnet",
                Some("vpc_main"),
            ),
        ],
        nodes: vec![
            node(
                "caller_cloud",
                NodeKind::Actor,
                "Caller",
                Some("aws_cloud"),
                None,
            ),
            node(
                "rev_acct",
                NodeKind::Actor,
                "Reviewer",
                Some("aws_acct"),
                None,
            ),
            node(
                "gh_reg",
                NodeKind::ExternalSystem,
                "GitHub Repo",
                Some("reg_grp"),
                None,
            ),
            node(
                "traffic_vpc",
                NodeKind::TrafficSource,
                "Webhook Client",
                Some("vpc_main"),
                None,
            ),
            node(
                "users_sub",
                NodeKind::Resource,
                "End Users",
                Some("priv_sub"),
                Some(users_ref()),
            ),
        ],
        edges: Vec::new(),
        annotations: Vec::new(),
    });
    let snapshot = bad_doc.clone();
    let bad_report = validator.validate(&bad_doc, ValidatorOptions::default());
    assert_eq!(bad_doc, snapshot);
    let ext_warnings: Vec<_> = bad_report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_EXTERNAL_NODE_INSIDE_AWS_BOUNDARY)
        .collect();
    assert_eq!(ext_warnings.len(), 5, "got: {ext_warnings:?}");
    for w in &ext_warnings {
        assert_eq!(w.severity, Severity::Warning);
        assert!(w.message.contains("outside aws_cloud"));
    }

    // Valid: external/actor nodes at root, inside ExternalZone outside aws_cloud, or OnPremises.
    let good_doc = make_doc(Topology {
        containers: vec![
            container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None),
            container(
                "reg_east",
                ContainerKind::Region,
                "us-east-1",
                Some("aws_cloud"),
            ),
            container(
                "ext_zone",
                ContainerKind::ExternalZone,
                "External Systems",
                None,
            ),
            container("on_prem", ContainerKind::OnPremises, "On-Premises", None),
            container("root_grp", ContainerKind::ComponentGroup, "Triggers", None),
        ],
        nodes: vec![
            node("caller_root", NodeKind::Actor, "Developer", None, None),
            node(
                "caller_grp",
                NodeKind::TrafficSource,
                "Webhook Caller",
                Some("root_grp"),
                None,
            ),
            node(
                "github_ext",
                NodeKind::ExternalSystem,
                "GitHub Repository",
                Some("ext_zone"),
                None,
            ),
            node(
                "reviewer_ext",
                NodeKind::Actor,
                "Human Reviewer",
                Some("ext_zone"),
                None,
            ),
            node(
                "users_onprem",
                NodeKind::Resource,
                "Corporate Users",
                Some("on_prem"),
                Some(users_ref()),
            ),
            node(
                "fn_api",
                NodeKind::Service,
                "API Lambda",
                Some("reg_east"),
                Some(aws_svc("compute", "aws-lambda")),
            ),
        ],
        edges: vec![edge(
            "e_call",
            "caller_root",
            "fn_api",
            Some("Invoke"),
            None,
            EdgeDirection::OneWay,
        )],
        annotations: Vec::new(),
    });
    let good_report = validator.validate(&good_doc, ValidatorOptions::default());
    assert!(!good_report.has_errors(), "{:?}", good_report.issues);
    assert_eq!(
        good_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_EXTERNAL_NODE_INSIDE_AWS_BOUNDARY)
            .count(),
        0,
        "external nodes outside aws_cloud must not warn: {:?}",
        good_report.issues
    );
    Ok(())
}

#[test]
fn global_services_inside_region_warn_when_account_or_cloud_exists_outside_region() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    // Violating: IAM inside Region and Route 53 inside ComponentGroup inside Region
    // when AwsAccount exists above Region.
    let bad_doc = make_doc(Topology {
        containers: vec![
            container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None),
            container(
                "aws_acct",
                ContainerKind::AwsAccount,
                "App Account",
                Some("aws_cloud"),
            ),
            container(
                "reg_east",
                ContainerKind::Region,
                "us-east-1",
                Some("aws_acct"),
            ),
            container(
                "reg_grp",
                ContainerKind::ComponentGroup,
                "Security",
                Some("reg_east"),
            ),
        ],
        nodes: vec![
            node(
                "iam_in_reg",
                NodeKind::Service,
                "IAM Role",
                Some("reg_east"),
                Some(aws_svc(
                    "security-identity",
                    "aws-identity-and-access-management",
                )),
            ),
            node(
                "r53_in_reg_grp",
                NodeKind::Service,
                "Route 53",
                Some("reg_grp"),
                Some(aws_svc("networking-content-delivery", "amazon-route-53")),
            ),
            node(
                "lambda_in_reg",
                NodeKind::Service,
                "Lambda",
                Some("reg_east"),
                Some(aws_svc("compute", "aws-lambda")),
            ),
        ],
        edges: Vec::new(),
        annotations: Vec::new(),
    });
    let bad_report = validator.validate(&bad_doc, ValidatorOptions::default());
    assert!(!bad_report.has_errors(), "{:?}", bad_report.issues);
    let global_warnings: Vec<_> = bad_report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_GLOBAL_SERVICE_INSIDE_REGION)
        .collect();
    assert_eq!(global_warnings.len(), 2, "got: {global_warnings:?}");
    assert!(global_warnings
        .iter()
        .all(|w| w.message.contains("aws_account") && w.message.contains("outside region")));

    // Valid: Global services lifted into AwsAccount / AwsCloud outside Region; Regional Lambda stays in Region.
    let good_doc = make_doc(Topology {
        containers: bad_doc.pages[0].topology.containers.clone(),
        nodes: vec![
            node(
                "iam_in_acct",
                NodeKind::Service,
                "IAM Role",
                Some("aws_acct"),
                Some(aws_svc(
                    "security-identity",
                    "aws-identity-and-access-management",
                )),
            ),
            node(
                "cf_in_cloud",
                NodeKind::Service,
                "CloudFront",
                Some("aws_cloud"),
                Some(aws_svc("networking-content-delivery", "amazon-cloudfront")),
            ),
            node(
                "lambda_in_reg",
                NodeKind::Service,
                "Lambda",
                Some("reg_east"),
                Some(aws_svc("compute", "aws-lambda")),
            ),
        ],
        edges: Vec::new(),
        annotations: Vec::new(),
    });
    let good_report = validator.validate(&good_doc, ValidatorOptions::default());
    assert!(!good_report.has_errors(), "{:?}", good_report.issues);
    assert_eq!(
        good_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_GLOBAL_SERVICE_INSIDE_REGION)
            .count(),
        0,
        "global services outside region must not warn: {:?}",
        good_report.issues
    );

    // Also valid: Region without any AwsAccount/AwsCloud container does not emit lift-to-account warning.
    let region_only_doc = make_doc(Topology {
        containers: vec![container(
            "reg_only",
            ContainerKind::Region,
            "us-east-1",
            None,
        )],
        nodes: vec![node(
            "iam_reg_only",
            NodeKind::Service,
            "IAM Role",
            Some("reg_only"),
            Some(aws_svc(
                "security-identity",
                "aws-identity-and-access-management",
            )),
        )],
        edges: Vec::new(),
        annotations: Vec::new(),
    });
    let region_only_report = validator.validate(&region_only_doc, ValidatorOptions::default());
    assert!(!region_only_report.has_errors());
    assert_eq!(
        region_only_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_GLOBAL_SERVICE_INSIDE_REGION)
            .count(),
        0
    );
    Ok(())
}

#[test]
fn misattributed_secret_and_repo_edges_warn_on_violations_and_pass_clean_flows() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let validator = ArchitectureValidator::new(&registry);

    // Violating:
    // 1) SSM Parameter Store edge carries "Read allowlist" / "handler.py"
    // 2) Secrets Manager edge carries "Open PR to main.tf"
    // 3) GitHub Repository target has only "Branch + commit + PR" without source-read wording
    let bad_doc = make_doc(Topology {
        containers: vec![
            container("aws_cloud", ContainerKind::AwsCloud, "AWS Cloud", None),
            container(
                "reg_east",
                ContainerKind::Region,
                "us-east-1",
                Some("aws_cloud"),
            ),
            container("ext_zone", ContainerKind::ExternalZone, "External", None),
        ],
        nodes: vec![
            node(
                "fix_lambda",
                NodeKind::Service,
                "Remediation Lambda",
                Some("reg_east"),
                Some(aws_svc("compute", "aws-lambda")),
            ),
            node(
                "ssm_param",
                NodeKind::Service,
                "SSM Parameter Store",
                Some("reg_east"),
                Some(aws_svc("management-tools", "aws-systems-manager")),
            ),
            node(
                "secrets_mgr",
                NodeKind::Service,
                "Secrets Manager",
                Some("reg_east"),
                Some(aws_svc("security-identity", "aws-secrets-manager")),
            ),
            node(
                "github_repo",
                NodeKind::ExternalSystem,
                "GitHub Repository",
                Some("ext_zone"),
                None,
            ),
        ],
        edges: vec![
            edge(
                "e_bad_ssm",
                "fix_lambda",
                "ssm_param",
                Some("Read allowlist"),
                Some("Checks handler.py path allowlist"),
                EdgeDirection::OneWay,
            ),
            edge(
                "e_bad_secrets",
                "fix_lambda",
                "secrets_mgr",
                Some("Open PR"),
                Some("Patches infra/main.tf on feature branch"),
                EdgeDirection::OneWay,
            ),
            edge(
                "e_repo_write_only",
                "fix_lambda",
                "github_repo",
                Some("Branch + commit + PR"),
                Some("Opens pull request"),
                EdgeDirection::OneWay,
            ),
        ],
        annotations: Vec::new(),
    });
    let bad_report = validator.validate(&bad_doc, ValidatorOptions::default());
    assert!(!bad_report.has_errors(), "{:?}", bad_report.issues);
    let secret_warnings: Vec<_> = bad_report
        .warnings()
        .filter(|w| w.code == validator_codes::BP_MISATTRIBUTED_SECRET_EDGE)
        .collect();
    assert_eq!(secret_warnings.len(), 3, "got: {secret_warnings:?}");
    assert!(secret_warnings
        .iter()
        .any(|w| w.path == "pages[0].topology.edges[0]"));
    assert!(secret_warnings
        .iter()
        .any(|w| w.path == "pages[0].topology.edges[1]"));
    assert!(secret_warnings
        .iter()
        .any(|w| w.path == "pages[0].topology.nodes[3]"));

    // Valid: SSM strictly for GetParameter/Read token (SecureString), Secrets Manager for GetSecretValue,
    // GitHub Repository with Read allowlist + Branch + commit + PR, plus Human Reviewer approval.
    let mut good_doc = bad_doc;
    good_doc.pages[0].topology.nodes.push(node(
        "human_reviewer",
        NodeKind::Actor,
        "Human Reviewer",
        Some("ext_zone"),
        None,
    ));
    good_doc.pages[0].topology.edges = vec![
        edge(
            "e_ok_ssm",
            "fix_lambda",
            "ssm_param",
            Some("GetParameter (Decrypt)"),
            Some("Read GitHub token via GetParameter WithDecryption=true (SecureString)"),
            EdgeDirection::OneWay,
        ),
        edge(
            "e_ok_secrets",
            "fix_lambda",
            "secrets_mgr",
            Some("GetSecretValue"),
            Some("Read token for API auth"),
            EdgeDirection::OneWay,
        ),
        edge(
            "e_ok_gh_read",
            "fix_lambda",
            "github_repo",
            Some("Read allowlist"),
            Some("Reads allowlisted src/handler.py"),
            EdgeDirection::OneWay,
        ),
        edge(
            "e_ok_gh_pr",
            "fix_lambda",
            "github_repo",
            Some("Branch + commit + PR"),
            Some("Creates branch and opens pull request"),
            EdgeDirection::OneWay,
        ),
        edge(
            "e_ok_rev",
            "human_reviewer",
            "github_repo",
            Some("Review & Approve PR"),
            None,
            EdgeDirection::OneWay,
        ),
    ];
    let good_report = validator.validate(&good_doc, ValidatorOptions::default());
    assert!(!good_report.has_errors(), "{:?}", good_report.issues);
    assert_eq!(
        good_report
            .warnings()
            .filter(|w| w.code == validator_codes::BP_MISATTRIBUTED_SECRET_EDGE)
            .count(),
        0,
        "clean secret-read and paired repo edges must not warn: {:?}",
        good_report.issues
    );
    Ok(())
}
