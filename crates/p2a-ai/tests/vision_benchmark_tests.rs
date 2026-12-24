//! Offline deterministic Vision reconstruction benchmark tests (`u3-vision-bench`).

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use p2a_ai::{
    aggregate_suite_report, render_markdown_report, run_semantic_healing_request, BenchmarkTier,
    ExpectedContainer, ExpectedEdge, ExpectedNode, NoopProgressSink, SemanticHealConfig,
    SemanticHealRequest, SemanticHealStatus, VisionBenchmarkCase, VisionBenchmarkCaseInput,
    VisionBenchmarkManifest, VisionBenchmarkManifestEntry, VisionBenchmarkScorer,
    VisionGroundTruth,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiImageAttachment,
    AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck, NetworkState,
    NeverCancelled, PortError, TokenUsage,
};
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, CatalogEntryKind, CatalogRef, Container, ContainerKind,
    DocumentMeta, Edge, EdgeDirection, FlowDirection, Node, NodeKind, Topology,
};
use p2a_schema::{
    fingerprint_topology, AiSelection, AWS_CATALOG_ID, CURRENT_SCHEMA_VERSION,
    CURRENT_SPEC_REVISION,
};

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
        description: None,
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

fn mk_external_node(id: &str, kind: NodeKind, label: &str, parent: Option<&str>) -> Node {
    Node {
        id: id.to_string(),
        kind,
        label: label.to_string(),
        subtitle: None,
        parent: parent.map(str::to_string),
        catalog_ref: None,
        icon_ref: None,
        metadata: BTreeMap::new(),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    }
}

fn mk_bidir_edge(id: &str, from: &str, to: &str) -> Edge {
    Edge {
        direction: EdgeDirection::Bidirectional,
        ..mk_edge(id, from, to)
    }
}

#[test]
fn scorer_v2_disambiguates_subtitles_and_source_target_ids() {
    let ground_truth = VisionGroundTruth {
        case_id: "repeated-lambda-subtitles".to_string(),
        containers: vec![ExpectedContainer {
            id: Some("c_aws".to_string()),
            kind: ContainerKind::AwsCloud,
            label: "AWS Cloud".to_string(),
            parent: None,
            aliases: vec![],
        }],
        nodes: vec![
            ExpectedNode {
                id: Some("n_lam_ingest".to_string()),
                slug: "aws-lambda".to_string(),
                label: "AWS Lambda".to_string(),
                subtitle: Some("Ingest".to_string()),
                kind: None,
                aliases: vec![],
            },
            ExpectedNode {
                id: Some("n_lam_transform".to_string()),
                slug: "aws-lambda".to_string(),
                label: "AWS Lambda".to_string(),
                subtitle: Some("Transform".to_string()),
                kind: None,
                aliases: vec![],
            },
            ExpectedNode {
                id: Some("n_lam_notify".to_string()),
                slug: "aws-lambda".to_string(),
                label: "AWS Lambda".to_string(),
                subtitle: Some("Notify".to_string()),
                kind: None,
                aliases: vec![],
            },
        ],
        edges: vec![
            ExpectedEdge {
                source_id: Some("n_lam_ingest".to_string()),
                target_id: Some("n_lam_transform".to_string()),
                source_label_or_slug: "AWS Lambda".to_string(),
                target_label_or_slug: "AWS Lambda".to_string(),
                bidirectional: false,
            },
            ExpectedEdge {
                source_id: Some("n_lam_transform".to_string()),
                target_id: Some("n_lam_notify".to_string()),
                source_label_or_slug: "AWS Lambda".to_string(),
                target_label_or_slug: "AWS Lambda".to_string(),
                bidirectional: false,
            },
        ],
    };

    // Put predicted nodes in reversed order relative to expected to verify subtitle disambiguation
    let doc = make_doc(
        "repeated-lambda-subtitles",
        vec![mk_container(
            "c_aws",
            ContainerKind::AwsCloud,
            "AWS Cloud",
            None,
        )],
        vec![
            mk_node(
                "p_notify",
                "aws-lambda",
                "AWS Lambda",
                Some("Notify"),
                Some("c_aws"),
            ),
            mk_node(
                "p_transform",
                "aws-lambda",
                "AWS Lambda",
                Some("Transform"),
                Some("c_aws"),
            ),
            mk_node(
                "p_ingest",
                "aws-lambda",
                "AWS Lambda",
                Some("Ingest"),
                Some("c_aws"),
            ),
        ],
        vec![
            mk_edge("e1", "p_ingest", "p_transform"),
            mk_edge("e2", "p_transform", "p_notify"),
        ],
    );

    let report = VisionBenchmarkScorer::score(&doc, &ground_truth);
    assert!((report.nodes.f1 - 1.0).abs() < 1e-9);
    assert!((report.edges.f1 - 1.0).abs() < 1e-9);
    assert_eq!(report.extra_edges_count, 0);
    assert!(report.missing_nodes.is_empty());
    assert!(report.extra_nodes.is_empty());
}

#[test]
fn scorer_v2_bidirectional_matching_and_one_way_warning() {
    let ground_truth = VisionGroundTruth {
        case_id: "bidir-test".to_string(),
        containers: vec![],
        nodes: vec![
            ExpectedNode {
                id: Some("n_ec2".to_string()),
                slug: "amazon-ec2".to_string(),
                label: "Amazon EC2".to_string(),
                subtitle: None,
                kind: None,
                aliases: vec![],
            },
            ExpectedNode {
                id: Some("n_rds".to_string()),
                slug: "amazon-rds".to_string(),
                label: "Amazon RDS".to_string(),
                subtitle: None,
                kind: None,
                aliases: vec![],
            },
        ],
        edges: vec![ExpectedEdge {
            source_id: Some("n_ec2".to_string()),
            target_id: Some("n_rds".to_string()),
            source_label_or_slug: "Amazon EC2".to_string(),
            target_label_or_slug: "Amazon RDS".to_string(),
            bidirectional: true,
        }],
    };

    // Bidirectional edge matches even in reverse (RDS <-> EC2)
    let doc_ok = make_doc(
        "bidir-ok",
        vec![],
        vec![
            mk_node("p_ec2", "amazon-ec2", "Amazon EC2", None, None),
            mk_node("p_rds", "amazon-rds", "Amazon RDS", None, None),
        ],
        vec![mk_bidir_edge("e1", "p_rds", "p_ec2")],
    );
    let rep_ok = VisionBenchmarkScorer::score(&doc_ok, &ground_truth);
    assert_eq!(rep_ok.edges.matched, 1);
    assert!((rep_ok.edges.f1 - 1.0).abs() < 1e-9);
    assert!(rep_ok.direction_warnings.is_empty());

    // OneWay edge between bidirectional endpoints must NOT match and must warn
    let doc_warn = make_doc(
        "bidir-warn",
        vec![],
        vec![
            mk_node("p_ec2", "amazon-ec2", "Amazon EC2", None, None),
            mk_node("p_rds", "amazon-rds", "Amazon RDS", None, None),
        ],
        vec![mk_edge("e1", "p_ec2", "p_rds")],
    );
    let rep_warn = VisionBenchmarkScorer::score(&doc_warn, &ground_truth);
    assert_eq!(rep_warn.edges.matched, 0);
    assert_eq!(rep_warn.extra_edges_count, 1);
    assert!(
        rep_warn
            .direction_warnings
            .iter()
            .any(|w| w.contains("expected bidirectional edge")),
        "expected bidirectional warning, got {:?}",
        rep_warn.direction_warnings
    );
}

#[test]
fn scorer_v2_external_system_and_quicksight_equivalence() {
    let ground_truth = VisionGroundTruth {
        case_id: "external-and-quicksight".to_string(),
        containers: vec![],
        nodes: vec![
            ExpectedNode {
                id: Some("n_dev".to_string()),
                slug: "".to_string(),
                label: "Developer".to_string(),
                subtitle: None,
                kind: Some(NodeKind::Actor),
                aliases: vec!["Developer Workstation".to_string()],
            },
            ExpectedNode {
                id: Some("n_git".to_string()),
                slug: "external_system".to_string(),
                label: "GitHub Actions".to_string(),
                subtitle: None,
                kind: Some(NodeKind::ExternalSystem),
                aliases: vec!["CI".to_string()],
            },
            ExpectedNode {
                id: Some("n_qs".to_string()),
                slug: "amazon-quicksight".to_string(),
                label: "Amazon QuickSight".to_string(),
                subtitle: None,
                kind: None,
                aliases: vec!["QuickSight".to_string()],
            },
        ],
        edges: vec![ExpectedEdge {
            source_id: Some("n_dev".to_string()),
            target_id: Some("n_git".to_string()),
            source_label_or_slug: "Developer".to_string(),
            target_label_or_slug: "GitHub Actions".to_string(),
            bidirectional: false,
        }],
    };

    let doc = make_doc(
        "external-and-quicksight",
        vec![],
        vec![
            mk_external_node("p_dev", NodeKind::Actor, "Developer Workstation", None),
            mk_external_node("p_git", NodeKind::ExternalSystem, "GitHub Actions", None),
            mk_node("p_qs", "amazon-quick", "Amazon Quick", None, None),
        ],
        vec![
            mk_edge("e1", "p_dev", "p_git"),
            mk_edge("e_extra", "p_git", "p_qs"),
        ],
    );

    let report = VisionBenchmarkScorer::score(&doc, &ground_truth);
    assert_eq!(report.nodes.matched, 3);
    assert!((report.nodes.f1 - 1.0).abs() < 1e-9);
    assert_eq!(report.edges.matched, 1);
    assert_eq!(report.extra_edges_count, 1);
    assert!(report.missing_nodes.is_empty());
    assert!(report.extra_nodes.is_empty());
}

#[test]
fn scorer_v2_telemetry_suite_aggregation_and_markdown_report() {
    let gt_a1 = VisionGroundTruth {
        case_id: "case-a1".to_string(),
        containers: vec![ExpectedContainer {
            id: Some("c_aws".to_string()),
            kind: ContainerKind::AwsCloud,
            label: "AWS Cloud".to_string(),
            parent: None,
            aliases: vec![],
        }],
        nodes: vec![
            ExpectedNode {
                id: Some("u".to_string()),
                slug: "users".to_string(),
                label: "Users".to_string(),
                subtitle: None,
                kind: Some(NodeKind::Actor),
                aliases: vec![],
            },
            ExpectedNode {
                id: Some("s3".to_string()),
                slug: "amazon-simple-storage-service".to_string(),
                label: "Amazon S3".to_string(),
                subtitle: None,
                kind: None,
                aliases: vec![],
            },
        ],
        edges: vec![ExpectedEdge {
            source_id: Some("u".to_string()),
            target_id: Some("s3".to_string()),
            source_label_or_slug: "Users".to_string(),
            target_label_or_slug: "Amazon S3".to_string(),
            bidirectional: false,
        }],
    };
    let gt_b1 = gt_a1.clone();
    let mut gt_b1_named = gt_b1;
    gt_b1_named.case_id = "case-b1".to_string();

    // Pass 1 misses the edge; Pass 2 adds the edge and fixes F1 to 1.0
    let p1_doc = make_doc(
        "case-a1-p1",
        vec![mk_container(
            "c_aws",
            ContainerKind::AwsCloud,
            "AWS Cloud",
            None,
        )],
        vec![
            mk_node("u", "users", "Users", None, None),
            mk_node(
                "s3",
                "amazon-simple-storage-service",
                "Amazon S3",
                None,
                Some("c_aws"),
            ),
        ],
        vec![],
    );
    let p2_doc = make_doc(
        "case-a1-p2",
        vec![mk_container(
            "c_aws",
            ContainerKind::AwsCloud,
            "AWS Cloud",
            None,
        )],
        vec![
            mk_node("u", "users", "Users", None, None),
            mk_node(
                "s3",
                "amazon-simple-storage-service",
                "Amazon S3",
                None,
                Some("c_aws"),
            ),
        ],
        vec![mk_edge("e1", "u", "s3")],
    );

    let single = VisionBenchmarkScorer::score_with_telemetry(
        &p2_doc,
        Some(&p1_doc),
        &gt_a1,
        Some(1250),
        Some(900),
    );
    assert_eq!(single.elapsed_ms, Some(1250));
    assert_eq!(single.total_tokens, Some(900));
    assert!(single.pass1_overall_f1.is_some_and(|v| v < 1.0));
    assert_eq!(single.pass2_overall_f1, Some(1.0));
    assert!(single.pass_delta_f1.is_some_and(|d| d > 0.2));

    let manifest = VisionBenchmarkManifest {
        schema_version: 1,
        suite_id: "suite-test".to_string(),
        cases: vec![
            VisionBenchmarkManifestEntry {
                case_id: "case-a1".to_string(),
                image_file: "15.png".to_string(),
                tier: BenchmarkTier::TierA,
                is_preflight: true,
                expected_file: Some("15.expected.json".to_string()),
                title: "Case A1".to_string(),
                notes: String::new(),
            },
            VisionBenchmarkManifestEntry {
                case_id: "case-b1".to_string(),
                image_file: "4.jpg".to_string(),
                tier: BenchmarkTier::TierB,
                is_preflight: false,
                expected_file: Some("4.expected.json".to_string()),
                title: "Case B1".to_string(),
                notes: String::new(),
            },
            VisionBenchmarkManifestEntry {
                case_id: "case-c1".to_string(),
                image_file: "10.png".to_string(),
                tier: BenchmarkTier::TierC,
                is_preflight: false,
                expected_file: None,
                title: "Case C1".to_string(),
                notes: String::new(),
            },
        ],
    };

    let mut gts = BTreeMap::new();
    gts.insert("case-a1".to_string(), gt_a1);
    gts.insert("case-b1".to_string(), gt_b1_named);

    let base_inputs = vec![
        VisionBenchmarkCaseInput {
            case_id: "case-a1".to_string(),
            status: "ready_for_approval".to_string(),
            predicted: Some(p1_doc.clone()),
            pass1_predicted: None,
            elapsed_ms: Some(1000),
            total_tokens: Some(400),
            rounds_used: Some(1),
            validation_errors: 0,
            validation_warnings: 1,
            error: None,
        },
        VisionBenchmarkCaseInput {
            case_id: "case-b1".to_string(),
            status: "validation_failed".to_string(),
            predicted: None,
            pass1_predicted: None,
            elapsed_ms: Some(2000),
            total_tokens: Some(600),
            rounds_used: Some(3),
            validation_errors: 2,
            validation_warnings: 0,
            error: Some("validation_failed".to_string()),
        },
        VisionBenchmarkCaseInput {
            case_id: "case-c1".to_string(),
            status: "validation_failed".to_string(),
            predicted: None,
            pass1_predicted: None,
            elapsed_ms: Some(500),
            total_tokens: Some(200),
            rounds_used: Some(3),
            validation_errors: 1,
            validation_warnings: 0,
            error: None,
        },
    ];
    let baseline = aggregate_suite_report(
        &manifest,
        &gts,
        &base_inputs,
        "baseline",
        Some("openai_compatible"),
        Some("test-model"),
        Some("https://example.invalid/v1"),
    );

    let opt_inputs = vec![
        VisionBenchmarkCaseInput {
            case_id: "case-a1".to_string(),
            status: "ready_for_approval".to_string(),
            predicted: Some(p2_doc.clone()),
            pass1_predicted: Some(p1_doc),
            elapsed_ms: Some(1250),
            total_tokens: Some(900),
            rounds_used: Some(2),
            validation_errors: 0,
            validation_warnings: 0,
            error: None,
        },
        VisionBenchmarkCaseInput {
            case_id: "case-b1".to_string(),
            status: "ready_for_approval".to_string(),
            predicted: Some(p2_doc),
            pass1_predicted: None,
            elapsed_ms: Some(1100),
            total_tokens: Some(500),
            rounds_used: Some(1),
            validation_errors: 0,
            validation_warnings: 0,
            error: None,
        },
        VisionBenchmarkCaseInput {
            case_id: "case-c1".to_string(),
            status: "validation_failed".to_string(),
            predicted: None,
            pass1_predicted: None,
            elapsed_ms: Some(450),
            total_tokens: Some(180),
            rounds_used: Some(3),
            validation_errors: 1,
            validation_warnings: 0,
            error: None,
        },
    ];
    let optimized = aggregate_suite_report(
        &manifest,
        &gts,
        &opt_inputs,
        "optimized",
        Some("openai_compatible"),
        Some("test-model"),
        Some("https://example.invalid/v1"),
    );

    assert_eq!(optimized.tiers.len(), 3);
    let tier_a = &optimized.tiers[0];
    assert_eq!(tier_a.tier, BenchmarkTier::TierA);
    assert_eq!(tier_a.total_cases, 1);
    assert_eq!(tier_a.scored_cases, 1);
    assert_eq!(tier_a.passed_cases, 1);
    assert!((tier_a.mean_overall_f1 - 1.0).abs() < 1e-9);
    assert!((tier_a.validation_retry_rate - 0.0).abs() < 1e-9);
    assert!(tier_a.mean_pass_delta_f1.is_some_and(|d| d > 0.2));
    assert_eq!(tier_a.total_elapsed_ms, 1250);
    assert_eq!(tier_a.total_tokens, 900);

    let tier_b_base = &baseline.tiers[1];
    assert_eq!(tier_b_base.failed_cases, 1);
    assert!((tier_b_base.mean_overall_f1 - 0.0).abs() < 1e-9);
    assert!((tier_b_base.validation_retry_rate - 1.0).abs() < 1e-9);

    let tier_c = &optimized.tiers[2];
    assert_eq!(tier_c.tier, BenchmarkTier::TierC);
    assert_eq!(tier_c.total_cases, 1);
    assert_eq!(tier_c.scored_cases, 0);

    let md = render_markdown_report(&optimized, Some(&baseline));
    assert!(md.contains("# Vision Benchmark Report (`optimized`)"));
    assert!(md.contains("## Tier Summary"));
    assert!(md.contains("## Before vs After (Tier Deltas)"));
    assert!(md.contains("## Per-Image F1 Breakdown"));
    assert!(md.contains("| Tier A |"));
    assert!(md.contains("`case-a1`"));
}

fn block_on_ready<F: Future>(fut: F) -> Option<F::Output> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(val) => Some(val),
        Poll::Pending => None,
    }
}

struct Pass2CaptureProvider {
    pass1_reply: String,
    pass2_reply: String,
    calls: Mutex<usize>,
}

impl AiProviderPort for Pass2CaptureProvider {
    fn provider_id(&self) -> &'static str {
        "mock-pass2-capture"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "mock-pass2-capture".to_string(),
            model_id: "mock-v1".to_string(),
            supports_vision: true,
            supports_tool_calls: false,
            supports_structured_json: true,
            supports_streaming: false,
            max_context_bytes: 128 * 1024,
            max_output_tokens: 4096,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-test".to_string(),
        }
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        _hooks: AiExecutionHooks,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            let idx = {
                let mut g = self.calls.lock().unwrap_or_else(|e| e.into_inner());
                let cur = *g;
                *g += 1;
                cur
            };
            let content = if idx == 0 {
                self.pass1_reply.clone()
            } else {
                self.pass2_reply.clone()
            };
            Ok(AiCompletionResponse {
                provider_id: "mock-pass2-capture".to_string(),
                model_id: "mock-v1".to_string(),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(100),
                    output_tokens: Some(50),
                    total_tokens: Some(150),
                },
            })
        })
    }
}

#[test]
fn pass1_document_captured_when_pass2_succeeds() -> Result<(), Box<dyn std::error::Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let base_doc = make_doc("base", vec![], vec![], vec![]);
    let base_fp = fingerprint_topology(&base_doc)?;

    // Pass 1 has an isolated S3 node so Pass 2 triggers
    let pass1_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Pass 1",
        "source": { "actor": "ai", "request_id": "p1-cap" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_node", "node": { "id": "users", "kind": "actor", "label": "Users" } },
            { "op": "add_node", "node": { "id": "apigw", "kind": "service", "label": "Amazon API Gateway", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "lambda", "kind": "service", "label": "AWS Lambda", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "s3_iso", "kind": "service", "label": "Amazon S3", "parent": "aws_cloud" } },
            { "op": "add_edge", "edge": { "id": "e1", "from": "users", "to": "apigw", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e2", "from": "apigw", "to": "lambda", "direction": "one_way" } }
        ]
    })
    .to_string();

    let mut parsed_p1 = p2a_ai::extract_and_parse_wire_patch(&pass1_patch)?;
    p2a_ai::canonicalize_patch_catalog_refs(&mut parsed_p1, &registry);
    let pass1_doc_expected = match p2a_schema::apply_topology_patch(&base_doc, &parsed_p1)? {
        p2a_schema::PatchApplyOutcome::Applied { document, .. } => *document,
        p2a_schema::PatchApplyOutcome::Conflict { .. } => return Err("unexpected conflict".into()),
    };
    let p1_fp = fingerprint_topology(&pass1_doc_expected)?;

    let pass2_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": p1_fp,
        "summary": "Connect isolated S3",
        "source": { "actor": "ai", "request_id": "p1-cap" },
        "operations": [
            { "op": "add_edge", "edge": { "id": "e3", "from": "lambda", "to": "s3_iso", "direction": "one_way" } }
        ]
    })
    .to_string();

    let provider = Pass2CaptureProvider {
        pass1_reply: pass1_patch,
        pass2_reply: pass2_patch,
        calls: Mutex::new(0),
    };
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        image_attachments: vec![AiImageAttachment {
            mime_type: "image/png".to_string(),
            base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==".to_string(),
        }],
        ..SemanticHealConfig::default()
    };

    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider,
        registry: &registry,
        base_doc: &base_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "p1-cap",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future pending")??;

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome.rounds_used, 2);
    let p1 = outcome
        .pass1_document
        .as_ref()
        .ok_or("missing pass1_document")?;
    let p2 = outcome
        .proposed_document
        .as_ref()
        .ok_or("missing proposed_document")?;
    assert_eq!(p1.pages[0].topology.edges.len(), 2);
    assert_eq!(p2.pages[0].topology.edges.len(), 3);
    Ok(())
}

#[test]
fn scorer_v2_gamelift_servers_and_streams_equivalence() {
    let doc = make_doc(
        "gamelift-eq",
        vec![],
        vec![mk_node(
            "gl",
            "amazon-gamelift-servers",
            "Amazon GameLift Servers",
            None,
            None,
        )],
        vec![],
    );
    let expected = VisionGroundTruth {
        case_id: "gamelift-eq".to_string(),
        containers: vec![],
        nodes: vec![ExpectedNode {
            id: Some("gl_exp".to_string()),
            slug: "amazon-gamelift".to_string(),
            label: "Amazon GameLift".to_string(),
            subtitle: None,
            kind: None,
            aliases: vec![],
        }],
        edges: vec![],
    };
    let report = VisionBenchmarkScorer::score(&doc, &expected);
    assert_eq!(report.nodes.matched, 1);
    assert!((report.nodes.f1 - 1.0).abs() < 1e-9);
}
