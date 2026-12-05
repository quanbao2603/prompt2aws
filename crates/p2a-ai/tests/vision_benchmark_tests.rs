//! Offline deterministic Vision reconstruction benchmark tests (`u3-vision-bench`).

use std::collections::BTreeMap;

use p2a_ai::{VisionBenchmarkCase, VisionBenchmarkScorer};
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, CatalogEntryKind, CatalogRef, Container, ContainerKind,
    DocumentMeta, Edge, EdgeDirection, FlowDirection, Node, NodeKind, Topology,
};
use p2a_schema::{AWS_CATALOG_ID, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION};

const FIXTURE_3TIER: &str =
    include_str!("../../../fixtures/vision-benchmark/synthetic-3tier.expected.json");
const FIXTURE_EDA: &str =
    include_str!("../../../fixtures/vision-benchmark/synthetic-eda.expected.json");
const FIXTURE_DISCOVERY: &str =
    include_str!("../../../fixtures/vision-benchmark/synthetic-discovery.expected.json");

fn load_case(raw: &str) -> Result<VisionBenchmarkCase, serde_json::Error> {
    serde_json::from_str(raw)
}

fn make_doc(
    id: &str,
    containers: Vec<Container>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 1,
        meta: DocumentMeta {
            id: id.to_string(),
            title: id.to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Architecture".to_string(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology {
                containers,
                nodes,
                edges,
                annotations: Vec::new(),
            },
            layout_overrides: Default::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    }
}

fn mk_container(id: &str, kind: ContainerKind, label: &str, parent: Option<&str>) -> Container {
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

fn mk_node(
    id: &str,
    slug: &str,
    label: &str,
    subtitle: Option<&str>,
    parent: Option<&str>,
) -> Node {
    Node {
        id: id.to_string(),
        kind: if slug == "users" {
            NodeKind::Actor
        } else {
            NodeKind::Service
        },
        label: label.to_string(),
        subtitle: subtitle.map(str::to_string),
        parent: parent.map(str::to_string),
        catalog_ref: Some(CatalogRef {
            catalog_id: AWS_CATALOG_ID.to_string(),
            entry_id: format!("service:aws:{slug}"),
            kind: if slug == "users" {
                CatalogEntryKind::Resource
            } else {
                CatalogEntryKind::Service
            },
            category: None,
            slug: slug.to_string(),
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

fn mk_edge(id: &str, from: &str, to: &str) -> Edge {
    Edge {
        id: id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        label: None,
        direction: EdgeDirection::OneWay,
        relation: None,
        style: None,
        iac_dependency: None,
        simulation_action: None,
    }
}

fn build_synthetic_3tier_doc() -> ArchitectureDocument {
    make_doc(
        "synthetic-3tier",
        vec![
            mk_container("c_aws", ContainerKind::AwsCloud, "AWS Cloud", None),
            mk_container("c_vpc", ContainerKind::Vpc, "VPC", Some("c_aws")),
            mk_container(
                "c_pub",
                ContainerKind::PublicSubnet,
                "Public Subnet",
                Some("c_vpc"),
            ),
            mk_container(
                "c_priv",
                ContainerKind::PrivateSubnet,
                "Private Subnet",
                Some("c_vpc"),
            ),
        ],
        vec![
            mk_node("n_users", "users", "Users", None, None),
            mk_node(
                "n_cf",
                "amazon-cloudfront",
                "Amazon CloudFront",
                None,
                Some("c_aws"),
            ),
            mk_node("n_waf", "aws-waf", "AWS WAF", None, Some("c_aws")),
            mk_node(
                "n_alb",
                "elastic-load-balancing-application-load-balancer",
                "Application Load Balancer",
                None,
                Some("c_pub"),
            ),
            mk_node("n_ec2", "amazon-ec2", "Amazon EC2", None, Some("c_priv")),
            mk_node("n_rds", "amazon-rds", "Amazon RDS", None, Some("c_priv")),
            mk_node(
                "n_s3",
                "amazon-simple-storage-service",
                "Amazon S3",
                None,
                Some("c_aws"),
            ),
        ],
        vec![
            mk_edge("e1", "n_users", "n_cf"),
            mk_edge("e2", "n_cf", "n_waf"),
            mk_edge("e3", "n_cf", "n_s3"),
            mk_edge("e4", "n_waf", "n_alb"),
            mk_edge("e5", "n_alb", "n_ec2"),
            mk_edge("e6", "n_ec2", "n_rds"),
        ],
    )
}

fn build_synthetic_eda_doc() -> ArchitectureDocument {
    make_doc(
        "synthetic-eda",
        vec![
            mk_container("c_aws", ContainerKind::AwsCloud, "AWS Cloud", None),
            mk_container(
                "c_ing",
                ContainerKind::ComponentGroup,
                "Order Ingestion",
                Some("c_aws"),
            ),
            mk_container(
                "c_wrk",
                ContainerKind::ComponentGroup,
                "Async Workers",
                Some("c_aws"),
            ),
        ],
        vec![
            mk_node("n_users", "users", "Users", None, None),
            mk_node(
                "n_apigw",
                "amazon-api-gateway",
                "Amazon API Gateway",
                None,
                Some("c_ing"),
            ),
            mk_node(
                "n_eb",
                "amazon-eventbridge",
                "Amazon EventBridge",
                None,
                Some("c_ing"),
            ),
            mk_node(
                "n_sns",
                "amazon-simple-notification-service",
                "Amazon SNS",
                None,
                Some("c_ing"),
            ),
            mk_node(
                "n_sqs",
                "amazon-simple-queue-service",
                "Amazon SQS",
                None,
                Some("c_wrk"),
            ),
            mk_node(
                "n_lambda",
                "aws-lambda",
                "Order Worker",
                None,
                Some("c_wrk"),
            ),
            mk_node(
                "n_ddb",
                "amazon-dynamodb",
                "Orders Table",
                None,
                Some("c_wrk"),
            ),
        ],
        vec![
            mk_edge("e1", "n_users", "n_apigw"),
            mk_edge("e2", "n_apigw", "n_eb"),
            mk_edge("e3", "n_eb", "n_sns"),
            mk_edge("e4", "n_sns", "n_sqs"),
            mk_edge("e5", "n_sqs", "n_lambda"),
            mk_edge("e6", "n_lambda", "n_ddb"),
        ],
    )
}

fn build_synthetic_discovery_doc() -> ArchitectureDocument {
    make_doc(
        "synthetic-discovery",
        vec![
            mk_container("c_aws", ContainerKind::AwsCloud, "AWS Cloud", None),
            mk_container(
                "c_web",
                ContainerKind::ComponentGroup,
                "Web UI component",
                Some("c_aws"),
            ),
            mk_container("c_vpc", ContainerKind::Vpc, "VPC", Some("c_aws")),
            mk_container(
                "c_priv",
                ContainerKind::PrivateSubnet,
                "Private subnet",
                Some("c_vpc"),
            ),
            mk_container(
                "c_data",
                ContainerKind::ComponentGroup,
                "Data component",
                Some("c_priv"),
            ),
            mk_container(
                "c_disc",
                ContainerKind::ComponentGroup,
                "Discovery component",
                Some("c_priv"),
            ),
        ],
        vec![
            mk_node("n_users", "users", "Users", None, None),
            mk_node(
                "n_cf",
                "amazon-cloudfront",
                "Amazon CloudFront",
                None,
                Some("c_web"),
            ),
            mk_node(
                "n_s3",
                "amazon-simple-storage-service",
                "Amazon S3 bucket",
                Some("WebUIBucket"),
                Some("c_web"),
            ),
            mk_node("n_waf", "aws-waf", "AWS WAF", None, Some("c_web")),
            mk_node(
                "n_appsync",
                "aws-appsync",
                "AWS AppSync",
                None,
                Some("c_web"),
            ),
            mk_node(
                "n_cognito",
                "amazon-cognito",
                "Amazon Cognito",
                None,
                Some("c_web"),
            ),
            mk_node(
                "n_l_set",
                "aws-lambda",
                "AWS Lambda",
                Some("Settings function"),
                Some("c_web"),
            ),
            mk_node(
                "n_ddb",
                "amazon-dynamodb",
                "Amazon DynamoDB",
                Some("Settings table"),
                Some("c_web"),
            ),
            mk_node(
                "n_l_grm",
                "aws-lambda",
                "AWS Lambda",
                Some("Gremlin Resolver"),
                Some("c_data"),
            ),
            mk_node(
                "n_neptune",
                "amazon-neptune",
                "Amazon Neptune",
                None,
                Some("c_data"),
            ),
            mk_node(
                "n_fargate",
                "aws-fargate",
                "AWS Fargate",
                None,
                Some("c_disc"),
            ),
            mk_node(
                "n_ecs",
                "amazon-elastic-container-service",
                "Amazon Elastic Container Service",
                None,
                Some("c_disc"),
            ),
            mk_node(
                "n_ecr",
                "amazon-elastic-container-registry",
                "Amazon Elastic Container Registry",
                None,
                Some("c_disc"),
            ),
            mk_node("n_cfg", "aws-config", "AWS Config", None, Some("c_aws")),
        ],
        vec![
            mk_edge("e01", "n_users", "n_cf"),
            mk_edge("e02", "n_cf", "n_s3"),
            mk_edge("e03", "n_cf", "n_waf"),
            mk_edge("e04", "n_waf", "n_appsync"),
            mk_edge("e05", "n_appsync", "n_cognito"),
            mk_edge("e06", "n_appsync", "n_l_set"),
            mk_edge("e07", "n_l_set", "n_ddb"),
            mk_edge("e08", "n_appsync", "n_l_grm"),
            mk_edge("e09", "n_l_grm", "n_neptune"),
            mk_edge("e10", "n_fargate", "n_appsync"),
            mk_edge("e11", "n_fargate", "n_ecs"),
            mk_edge("e12", "n_ecs", "n_ecr"),
            mk_edge("e13", "n_fargate", "n_cfg"),
        ],
    )
}

#[test]
fn exact_match_on_all_three_synthetic_ground_truths_scores_perfect_f1(
) -> Result<(), Box<dyn std::error::Error>> {
    let cases = [
        (load_case(FIXTURE_3TIER)?, build_synthetic_3tier_doc()),
        (load_case(FIXTURE_EDA)?, build_synthetic_eda_doc()),
        (
            load_case(FIXTURE_DISCOVERY)?,
            build_synthetic_discovery_doc(),
        ),
    ];

    for (case, doc) in cases {
        let report = VisionBenchmarkScorer::score(&doc, &case.ground_truth);
        assert_eq!(report.case_id, case.ground_truth.case_id);
        assert!(
            (report.containers.f1 - 1.0).abs() < 1e-9,
            "case {}",
            case.id
        );
        assert!((report.nodes.f1 - 1.0).abs() < 1e-9, "case {}", case.id);
        assert!((report.edges.f1 - 1.0).abs() < 1e-9, "case {}", case.id);
        assert!((report.overall_f1 - 1.0).abs() < 1e-9, "case {}", case.id);
        assert_eq!(report.isolated_node_count, 0, "case {}", case.id);
        assert!(
            report.direction_warnings.is_empty(),
            "case {}: {:?}",
            case.id,
            report.direction_warnings
        );
    }
    Ok(())
}

#[test]
fn missing_ecr_node_and_edge_deterministically_reduces_f1() -> Result<(), Box<dyn std::error::Error>>
{
    let case = load_case(FIXTURE_DISCOVERY)?;
    let mut doc = build_synthetic_discovery_doc();
    doc.pages[0].topology.nodes.retain(|n| n.id != "n_ecr");
    doc.pages[0]
        .topology
        .edges
        .retain(|e| e.to != "n_ecr" && e.from != "n_ecr");

    let report = VisionBenchmarkScorer::score(&doc, &case.ground_truth);
    assert_eq!(report.nodes.matched, 13);
    assert_eq!(report.nodes.expected, 14);
    assert_eq!(report.edges.matched, 12);
    assert_eq!(report.edges.expected, 13);
    assert!(report.nodes.recall < 1.0);
    assert!(report.edges.recall < 1.0);
    assert!(report.overall_f1 < 1.0);
    Ok(())
}

#[test]
fn reversed_and_passive_to_api_edges_drop_f1_and_emit_direction_warnings(
) -> Result<(), Box<dyn std::error::Error>> {
    let case = load_case(FIXTURE_DISCOVERY)?;
    let mut doc = build_synthetic_discovery_doc();
    // Reverse Settings function -> Settings table AND miswire DynamoDB -> AppSync + AWS Config -> Fargate
    for edge in &mut doc.pages[0].topology.edges {
        if edge.id == "e07" {
            edge.from = "n_ddb".to_string();
            edge.to = "n_l_set".to_string();
        } else if edge.id == "e13" {
            edge.from = "n_cfg".to_string();
            edge.to = "n_fargate".to_string();
        }
    }
    doc.pages[0]
        .topology
        .edges
        .push(mk_edge("e_bad_ddb_appsync", "n_ddb", "n_appsync"));

    let report = VisionBenchmarkScorer::score(&doc, &case.ground_truth);
    assert!(report.edges.f1 < 1.0);
    assert!(report.overall_f1 < 1.0);
    assert!(
        report
            .direction_warnings
            .iter()
            .any(|w| w.contains("reversed edge")),
        "expected reversed edge warning, got {:?}",
        report.direction_warnings
    );
    assert!(
        report
            .direction_warnings
            .iter()
            .any(|w| w.contains("passive/audit node")
                && w.contains("n_ddb")
                && w.contains("n_appsync")),
        "expected passive->API warning for DynamoDB -> AppSync, got {:?}",
        report.direction_warnings
    );
    assert!(
        report
            .direction_warnings
            .iter()
            .any(|w| w.contains("passive/audit node")
                && w.contains("n_cfg")
                && w.contains("n_fargate")),
        "expected passive->API warning for AWS Config -> Fargate, got {:?}",
        report.direction_warnings
    );
    Ok(())
}

#[test]
fn slug_aliases_match_and_duplicates_cannot_inflate_recall(
) -> Result<(), Box<dyn std::error::Error>> {
    let case = load_case(FIXTURE_3TIER)?;
    let mut doc = build_synthetic_3tier_doc();
    // Use short slug aliases + punctuation/case differences + duplicate VPC container
    doc.pages[0].topology.containers[1].label = "main_vpc".to_string();
    doc.pages[0].topology.containers[2].label = "public_subnet".to_string();
    doc.pages[0].topology.containers.push(mk_container(
        "c_vpc_dup",
        ContainerKind::Vpc,
        "VPC",
        Some("c_aws"),
    ));
    doc.pages[0].topology.nodes[3] = mk_node("n_alb", "alb", "ALB", None, Some("c_pub"));
    doc.pages[0].topology.nodes[4] = mk_node("n_ec2", "ec2", "EC2", None, Some("c_priv"));
    doc.pages[0].topology.nodes[5] = mk_node("n_rds", "rds", "RDS", None, Some("c_priv"));
    doc.pages[0].topology.nodes[6] = mk_node("n_s3", "s3", "S3", None, Some("c_aws"));
    // Add an isolated extra node
    doc.pages[0].topology.nodes.push(mk_node(
        "n_isolated",
        "lambda",
        "Orphan Lambda",
        None,
        Some("c_priv"),
    ));

    let report = VisionBenchmarkScorer::score(&doc, &case.ground_truth);
    assert_eq!(report.containers.matched, 4);
    assert!((report.containers.recall - 1.0).abs() < 1e-9);
    assert!(report.containers.precision < 1.0);
    assert_eq!(report.nodes.matched, 7);
    assert!((report.nodes.recall - 1.0).abs() < 1e-9);
    assert!(report.nodes.precision < 1.0);
    assert_eq!(report.isolated_node_count, 1);
    assert!(report.overall_f1 < 1.0);
    Ok(())
}

#[test]
fn empty_document_pages_handled_without_panic() -> Result<(), Box<dyn std::error::Error>> {
    let case = load_case(FIXTURE_EDA)?;
    let mut doc = build_synthetic_eda_doc();
    doc.pages.clear();

    let report = VisionBenchmarkScorer::score(&doc, &case.ground_truth);
    assert_eq!(report.nodes.matched, 0);
    assert_eq!(report.nodes.expected, case.ground_truth.nodes.len());
    assert!((report.overall_f1 - 0.0).abs() < 1e-9);
    assert_eq!(report.isolated_node_count, 0);
    Ok(())
}
