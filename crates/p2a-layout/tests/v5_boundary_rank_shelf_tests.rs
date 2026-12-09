//! Regression tests for v5 boundary-anchored cyclic rank ordering and compact
//! square-ish multi-component shelf packing.

use std::collections::BTreeMap;

use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::{
    ArchitectureDocument, ArchitecturePage, AwsRefSource, AwsResourceRef, Container, ContainerKind,
    DocumentMeta, Edge, EdgeDirection, FlowDirection, Node, NodeKind, Topology,
    CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn make_node(id: &str, kind: NodeKind, label: &str, parent: Option<&str>) -> Node {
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

fn make_container(
    id: &str,
    kind: ContainerKind,
    label: &str,
    parent: Option<&str>,
    region: Option<&str>,
) -> Container {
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
        aws_ref: region.map(|r| AwsResourceRef {
            arn: None,
            resource_id: None,
            region: Some(r.to_string()),
            source: AwsRefSource::Manual,
        }),
    }
}

fn make_edge(id: &str, from: &str, to: &str, label: Option<&str>) -> Edge {
    Edge {
        id: id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        label: label.map(str::to_string),
        description: None,
        direction: EdgeDirection::OneWay,
        relation: None,
        style: None,
        iac_dependency: None,
        simulation_action: None,
    }
}

fn wrap_doc(
    id: &str,
    direction: FlowDirection,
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
            id: "p1".to_string(),
            name: "Page 1".to_string(),
            direction,
            profiles: vec!["aws".to_string()],
            topology: Topology {
                containers,
                nodes,
                edges,
                annotations: Vec::new(),
            },
            layout_overrides: LayoutOverrides::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    }
}

#[test]
fn v4_self_healing_pipeline_orders_stages_left_to_right_without_column_inversion() -> TestResult {
    // Exact v4 self-healing incident pipeline with nested Observability & Orchestration scopes,
    // Test Caller outside AWS on left, IAM Roles in AWS Account outside Primary Region,
    // Orchestrator <-> CW Logs cyclic edges (2 forward vs 1 EventBridge -> Orchestrator),
    // and External / Human (GitHub Repository -> Human Reviewer) on right.
    let containers = vec![
        make_container(
            "aws_cloud",
            ContainerKind::AwsCloud,
            "AWS Cloud",
            None,
            None,
        ),
        make_container(
            "aws_account",
            ContainerKind::AwsAccount,
            "AWS Account",
            Some("aws_cloud"),
            None,
        ),
        make_container(
            "primary_region",
            ContainerKind::Region,
            "Primary Region",
            Some("aws_account"),
            Some("us-east-1"),
        ),
        make_container(
            "observability",
            ContainerKind::ComponentGroup,
            "Observability & Events",
            Some("primary_region"),
            None,
        ),
        make_container(
            "orchestration",
            ContainerKind::ComponentGroup,
            "Orchestration & Inference",
            Some("primary_region"),
            None,
        ),
        make_container(
            "external_human",
            ContainerKind::ExternalZone,
            "External / Human",
            None,
            None,
        ),
    ];

    let nodes = vec![
        make_node("test_caller", NodeKind::Actor, "Test Caller", None),
        make_node(
            "iam_roles",
            NodeKind::Service,
            "IAM Roles",
            Some("aws_account"),
        ),
        make_node(
            "demo_lambda",
            NodeKind::Service,
            "Demo Lambda",
            Some("primary_region"),
        ),
        make_node(
            "cw_logs",
            NodeKind::Service,
            "CW Logs",
            Some("observability"),
        ),
        make_node(
            "cw_alarm",
            NodeKind::Service,
            "CloudWatch Alarm",
            Some("observability"),
        ),
        make_node(
            "eventbridge_rule",
            NodeKind::Service,
            "EventBridge Rule",
            Some("observability"),
        ),
        make_node(
            "orchestrator",
            NodeKind::Service,
            "Orchestrator Lambda",
            Some("orchestration"),
        ),
        make_node(
            "ssm_parameter",
            NodeKind::Service,
            "SSM Parameter Store",
            Some("orchestration"),
        ),
        make_node(
            "bedrock_converse",
            NodeKind::Service,
            "Bedrock Converse API",
            Some("orchestration"),
        ),
        make_node(
            "github_repo",
            NodeKind::ExternalSystem,
            "GitHub Repository",
            Some("external_human"),
        ),
        make_node(
            "human_reviewer",
            NodeKind::Actor,
            "Human Reviewer",
            Some("external_human"),
        ),
    ];

    let edges = vec![
        make_edge(
            "e_caller_demo",
            "test_caller",
            "demo_lambda",
            Some("Invoke"),
        ),
        make_edge(
            "e_iam_demo",
            "iam_roles",
            "demo_lambda",
            Some("Execution Role"),
        ),
        make_edge(
            "e_iam_orch",
            "iam_roles",
            "orchestrator",
            Some("Execution Role"),
        ),
        make_edge(
            "e_demo_logs",
            "demo_lambda",
            "cw_logs",
            Some("Emit Error Logs"),
        ),
        make_edge("e_logs_alarm", "cw_logs", "cw_alarm", Some("Metric Filter")),
        make_edge(
            "e_alarm_eb",
            "cw_alarm",
            "eventbridge_rule",
            Some("ALARM Event"),
        ),
        make_edge(
            "e_eb_orch",
            "eventbridge_rule",
            "orchestrator",
            Some("Trigger"),
        ),
        // 2 Orchestrator -> CW Logs edges create a weight-2 cycle vs 1 EventBridge -> Orchestrator edge.
        make_edge(
            "e_orch_logs_read",
            "orchestrator",
            "cw_logs",
            Some("Query Error Logs"),
        ),
        make_edge(
            "e_orch_logs_write",
            "orchestrator",
            "cw_logs",
            Some("Write Audit Logs"),
        ),
        make_edge(
            "e_orch_ssm",
            "orchestrator",
            "ssm_parameter",
            Some("GetParameter"),
        ),
        make_edge(
            "e_orch_bedrock",
            "orchestrator",
            "bedrock_converse",
            Some("Converse API"),
        ),
        make_edge(
            "e_orch_gh_read",
            "orchestrator",
            "github_repo",
            Some("Read Allowlist"),
        ),
        make_edge(
            "e_orch_gh_pr",
            "orchestrator",
            "github_repo",
            Some("Open PR"),
        ),
        make_edge(
            "e_gh_reviewer",
            "github_repo",
            "human_reviewer",
            Some("Review & Approve PR"),
        ),
    ];

    let doc = wrap_doc(
        "v4_self_healing_grouped",
        FlowDirection::Lr,
        containers,
        nodes,
        edges,
    );
    let res = layout_page(
        &doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    assert!(
        res.quality.hard.is_clean(),
        "hard quality violations: {:?}",
        res.quality.hard
    );
    assert_eq!(res.quality.missing_visible_edge_labels, 0);

    // Outer scopes: Test Caller left of AWS Cloud left of External / Human.
    let caller_r = res.nodes["test_caller"].body_rect;
    let aws_cloud_r = res.containers["aws_cloud"].outer_rect;
    let iam_r = res.nodes["iam_roles"].body_rect;
    let region_r = res.containers["primary_region"].outer_rect;
    let demo_r = res.nodes["demo_lambda"].body_rect;
    let obs_r = res.containers["observability"].outer_rect;
    let orch_r = res.containers["orchestration"].outer_rect;
    let ext_r = res.containers["external_human"].outer_rect;
    let gh_r = res.nodes["github_repo"].body_rect;
    let rev_r = res.nodes["human_reviewer"].body_rect;

    assert!(
        caller_r.right() <= aws_cloud_r.x,
        "Test Caller ({caller_r:?}) must sit left of AWS Cloud ({aws_cloud_r:?})"
    );
    assert!(
        iam_r.right() <= region_r.x,
        "IAM Roles ({iam_r:?}) must sit left of Primary Region ({region_r:?})"
    );
    assert!(
        demo_r.right() <= obs_r.x,
        "Demo Lambda ({demo_r:?}) must sit left of Observability & Events ({obs_r:?})"
    );
    assert!(
        obs_r.right() <= orch_r.x,
        "Observability & Events ({obs_r:?}) must sit left of Orchestration & Inference ({orch_r:?})"
    );
    assert!(
        region_r.right() <= ext_r.x && aws_cloud_r.right() <= ext_r.x,
        "AWS Cloud/Region must sit left of External / Human ({ext_r:?})"
    );
    assert!(
        gh_r.right() <= rev_r.x,
        "GitHub Repository ({gh_r:?}) must sit left of Human Reviewer ({rev_r:?})"
    );

    // Internal ordering inside Observability & Events and Orchestration & Inference.
    assert!(
        res.nodes["cw_logs"].body_rect.right() <= res.nodes["cw_alarm"].body_rect.x,
        "CW Logs must sit left of CloudWatch Alarm"
    );
    assert!(
        res.nodes["cw_alarm"].body_rect.right() <= res.nodes["eventbridge_rule"].body_rect.x,
        "CloudWatch Alarm must sit left of EventBridge Rule"
    );
    assert!(
        res.nodes["orchestrator"].body_rect.right() <= res.nodes["ssm_parameter"].body_rect.x
            && res.nodes["orchestrator"].body_rect.right()
                <= res.nodes["bedrock_converse"].body_rect.x,
        "Orchestrator Lambda must sit left of SSM and Bedrock"
    );

    Ok(())
}

#[test]
fn v4_self_healing_flat_region_with_cycles_avoids_stage_inversion() -> TestResult {
    // Same v4 cyclic pipeline without intermediate Observability/Orchestration subcontainers:
    // Demo Lambda -> CW Logs -> CW Alarm -> EventBridge -> Orchestrator -> CW Logs (x2) -> GitHub.
    let containers = vec![
        make_container(
            "aws_cloud",
            ContainerKind::AwsCloud,
            "AWS Cloud",
            None,
            None,
        ),
        make_container(
            "primary_region",
            ContainerKind::Region,
            "Primary Region",
            Some("aws_cloud"),
            Some("us-east-1"),
        ),
        make_container(
            "external_human",
            ContainerKind::ExternalZone,
            "External / Human",
            None,
            None,
        ),
    ];

    let nodes = vec![
        make_node("test_caller", NodeKind::Actor, "Test Caller", None),
        make_node(
            "demo_lambda",
            NodeKind::Service,
            "Demo Lambda",
            Some("primary_region"),
        ),
        make_node(
            "cw_logs",
            NodeKind::Service,
            "CW Logs",
            Some("primary_region"),
        ),
        make_node(
            "cw_alarm",
            NodeKind::Service,
            "CloudWatch Alarm",
            Some("primary_region"),
        ),
        make_node(
            "eventbridge_rule",
            NodeKind::Service,
            "EventBridge Rule",
            Some("primary_region"),
        ),
        make_node(
            "orchestrator",
            NodeKind::Service,
            "Orchestrator Lambda",
            Some("primary_region"),
        ),
        make_node(
            "github_repo",
            NodeKind::ExternalSystem,
            "GitHub Repository",
            Some("external_human"),
        ),
        make_node(
            "human_reviewer",
            NodeKind::Actor,
            "Human Reviewer",
            Some("external_human"),
        ),
    ];

    let edges = vec![
        make_edge(
            "e_caller_demo",
            "test_caller",
            "demo_lambda",
            Some("Invoke"),
        ),
        make_edge("e_demo_logs", "demo_lambda", "cw_logs", Some("Emit Logs")),
        make_edge("e_logs_alarm", "cw_logs", "cw_alarm", Some("Filter")),
        make_edge("e_alarm_eb", "cw_alarm", "eventbridge_rule", Some("Alarm")),
        make_edge(
            "e_eb_orch",
            "eventbridge_rule",
            "orchestrator",
            Some("Trigger"),
        ),
        make_edge("e_orch_logs_1", "orchestrator", "cw_logs", Some("Query")),
        make_edge("e_orch_logs_2", "orchestrator", "cw_logs", Some("Audit")),
        make_edge(
            "e_orch_gh_1",
            "orchestrator",
            "github_repo",
            Some("Read Repo"),
        ),
        make_edge(
            "e_orch_gh_2",
            "orchestrator",
            "github_repo",
            Some("Open PR"),
        ),
        make_edge("e_gh_rev", "github_repo", "human_reviewer", Some("Approve")),
    ];

    let doc = wrap_doc(
        "v4_self_healing_flat",
        FlowDirection::Lr,
        containers,
        nodes,
        edges,
    );
    let res = layout_page(
        &doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    assert!(res.quality.hard.is_clean(), "{:?}", res.quality.hard);
    assert!(res.nodes["test_caller"].body_rect.right() <= res.nodes["demo_lambda"].body_rect.x);
    assert!(res.nodes["demo_lambda"].body_rect.right() <= res.nodes["cw_logs"].body_rect.x);
    assert!(res.nodes["cw_logs"].body_rect.right() <= res.nodes["cw_alarm"].body_rect.x);
    assert!(res.nodes["cw_alarm"].body_rect.right() <= res.nodes["eventbridge_rule"].body_rect.x);
    assert!(
        res.nodes["eventbridge_rule"].body_rect.right() <= res.nodes["orchestrator"].body_rect.x
    );
    assert!(res.nodes["orchestrator"].body_rect.right() <= res.nodes["github_repo"].body_rect.x);
    assert!(res.nodes["github_repo"].body_rect.right() <= res.nodes["human_reviewer"].body_rect.x);

    Ok(())
}

#[test]
fn multi_component_container_packs_compactly_without_ribbon_blowup_or_overlap() -> TestResult {
    // 6 independent service chains inside one container should pack into a compact 2D block
    // rather than stretching into a wide 1-row ribbon.
    let containers = vec![make_container(
        "cluster",
        ContainerKind::ComponentGroup,
        "Workload Cluster",
        None,
        None,
    )];
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for i in 0..6 {
        let a = format!("svc_a_{i}");
        let b = format!("svc_b_{i}");
        nodes.push(make_node(
            &a,
            NodeKind::Service,
            &format!("Ingress {i}"),
            Some("cluster"),
        ));
        nodes.push(make_node(
            &b,
            NodeKind::Service,
            &format!("Worker {i}"),
            Some("cluster"),
        ));
        edges.push(make_edge(&format!("e_{i}"), &a, &b, None));
    }

    let doc = wrap_doc("compact_shelf", FlowDirection::Lr, containers, nodes, edges);
    let res = layout_page(
        &doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    assert!(res.quality.hard.is_clean(), "{:?}", res.quality.hard);
    let rect = res.containers["cluster"].outer_rect;
    assert!(
        rect.w * 10 <= rect.h * 15 && rect.h * 10 <= rect.w * 15,
        "expected balanced compact container aspect ratio (~square), got {}x{}",
        rect.w,
        rect.h
    );

    Ok(())
}
