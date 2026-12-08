//! DQA-5 Geometry & Stress Matrix Verification Suite:
//! 1. Canonical `serverless_incident_remediation.p2a.yaml` across all 4 flow directions (`Lr`, `Rl`, `Tb`, `Bt`)
//!    and display modes (`Icon`, `Card`): containment, 0 missing labels, 0 hard overlaps,
//!    budget non-exhaustion, and clean `Orchestrator -> GitHub` (`Read Repo` / `Open PR`) routing.
//! 2. §3.5.3 Geometry stress matrix:
//!    - Mixed container direction (`Lr` page + `Tb` container), Global + Regional + VPC + External,
//!      multi-account/multi-region, empty/nested/collapsed boundaries
//!    - Hub degree 8+ and 16+, parallel edges, self-loop, back-edge, tiny/degenerate route
//!    - Pinned ports/nodes/waypoints/labels + intentionally infeasible pins (preserving overrides + diagnostics)
//!    - 5,000-edge stress cap (`<= 1,000,000` checks + `LAYOUT_LABEL_SEARCH_BUDGET_EXHAUSTED` + cancellation)

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use p2a_layout::codes;
use p2a_layout::{
    layout_page, ApproxTextMeasurer, LayoutError, LayoutLimits, LayoutOptions,
    LAYOUT_ENGINE_VERSION,
};
use p2a_schema::layout::{
    ContainerLayoutOverride, EdgeLayoutOverride, EdgeRoutingStyle, LayoutOverrides, LayoutTheme,
    NodeDisplayMode, NodeLayoutOverride, Point2D, PortAnchor, PortSide, ThemePreset,
};
use p2a_schema::{
    parse_yaml, ArchitectureDocument, ArchitecturePage, AwsRefSource, AwsResourceRef, Container,
    ContainerKind, DocumentMeta, Edge, EdgeDirection, FlowDirection, Node, NodeKind, Topology,
    CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const SERVERLESS_FIXTURE: &str =
    include_str!("../../../fixtures/schema/serverless_incident_remediation.p2a.yaml");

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
    layout_overrides: LayoutOverrides,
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
            layout_overrides,
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    }
}

fn assert_clean_geometry(
    res: &p2a_layout::LayoutResult,
    context: &str,
    check_collinear_and_edge_label_pair: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(res.layout_version, LAYOUT_ENGINE_VERSION, "{context}");
    assert_eq!(
        res.quality.hard.node_overlaps, 0,
        "{context}: node_overlaps={}",
        res.quality.hard.node_overlaps
    );
    assert_eq!(
        res.quality.hard.containment_violations, 0,
        "{context}: containment_violations={}",
        res.quality.hard.containment_violations
    );
    assert_eq!(
        res.quality.hard.sibling_container_overlaps, 0,
        "{context}: sibling_container_overlaps={}",
        res.quality.hard.sibling_container_overlaps
    );
    assert_eq!(
        res.quality.hard.edge_node_intersections, 0,
        "{context}: edge_node_intersections={}",
        res.quality.hard.edge_node_intersections
    );
    assert_eq!(
        res.quality.hard.non_orthogonal_segments, 0,
        "{context}: non_orthogonal_segments={}",
        res.quality.hard.non_orthogonal_segments
    );
    assert_eq!(
        res.quality.hard.non_finite_or_overflow, 0,
        "{context}: non_finite_or_overflow={}",
        res.quality.hard.non_finite_or_overflow
    );
    assert_eq!(
        res.quality.edge_label_body_overlaps, 0,
        "{context}: edge_label_body_overlaps={}",
        res.quality.edge_label_body_overlaps
    );
    assert_eq!(
        res.quality.edge_label_header_overlaps, 0,
        "{context}: edge_label_header_overlaps={}",
        res.quality.edge_label_header_overlaps
    );
    assert_eq!(
        res.quality.edge_label_annotation_overlaps, 0,
        "{context}: edge_label_annotation_overlaps={}",
        res.quality.edge_label_annotation_overlaps
    );
    assert_eq!(
        res.quality.edge_label_label_overlaps, 0,
        "{context}: edge_label_label_overlaps={}",
        res.quality.edge_label_label_overlaps
    );
    if check_collinear_and_edge_label_pair {
        assert_eq!(
            res.quality.hard.collinear_edge_overlaps, 0,
            "{context}: collinear_edge_overlaps={}",
            res.quality.hard.collinear_edge_overlaps
        );
    }
    assert_eq!(
        res.quality.missing_visible_edge_labels, 0,
        "{context}: missing_visible_edge_labels={}",
        res.quality.missing_visible_edge_labels
    );
    assert!(
        !res.quality.label_search_budget_exhausted,
        "{context}: label_search_budget_exhausted should be false"
    );
    Ok(())
}

#[test]
fn serverless_incident_remediation_geometry_is_clean_across_all_4_directions() -> TestResult {
    let base_doc = parse_yaml(SERVERLESS_FIXTURE)?;
    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();

    let regional_nodes = [
        "demo_lambda",
        "log_group_demo",
        "cloudwatch_alarm",
        "eventbridge_rule",
        "orchestrator_lambda",
        "log_group_orchestrator",
        "ssm_parameter",
        "bedrock_converse",
    ];
    let external_nodes = ["developer", "human_reviewer", "github"];

    for dir in [
        FlowDirection::Lr,
        FlowDirection::Rl,
        FlowDirection::Tb,
        FlowDirection::Bt,
    ] {
        for mode in [NodeDisplayMode::Icon, NodeDisplayMode::Card] {
            let mut doc = base_doc.clone();
            doc.pages[0].direction = dir;
            doc.pages[0].layout_overrides.theme = Some(LayoutTheme {
                preset: ThemePreset::AwsOfficial,
                edge_routing: EdgeRoutingStyle::Orthogonal,
                node_display: mode,
            });

            let res = layout_page(&doc, "page_main", &opts, &measurer, &|| false)?;
            let ctx = format!("serverless dir={dir:?} mode={mode:?}");
            assert_clean_geometry(&res, &ctx, true)?;

            // Containment: aws_cloud -> region_us_east_1 -> 8 regional nodes; 3 external nodes outside.
            let cloud_rect = res.containers["aws_cloud"].outer_rect;
            let region_rect = res.containers["region_us_east_1"].outer_rect;
            assert!(
                cloud_rect.contains_rect(region_rect),
                "{ctx}: aws_cloud must contain region_us_east_1"
            );
            for nid in regional_nodes {
                assert!(
                    region_rect.contains_rect(res.nodes[nid].total_bounds()),
                    "{ctx}: region_us_east_1 must contain '{nid}'"
                );
            }
            for nid in external_nodes {
                let nb = res.nodes[nid].total_bounds();
                assert!(
                    !cloud_rect.intersects_strict(nb) && !region_rect.intersects_strict(nb),
                    "{ctx}: external node '{nid}' must remain outside AWS Cloud & Region"
                );
            }

            // Orchestrator -> GitHub (Read Repo & Open PR) must route cleanly without absurd full-container detours.
            let region_perimeter_margin = i64::from(region_rect.w.min(region_rect.h)) / 2 + 120;
            for edge_id in ["e_orch_gh_read", "e_orch_gh_pr"] {
                let route = &res.edges[edge_id];
                assert!(
                    route.points.len() >= 2,
                    "{ctx}: '{edge_id}' must have at least 2 points"
                );
                let bends = route.points.len().saturating_sub(2);
                let route_len: i64 = route
                    .points
                    .windows(2)
                    .map(|w| w[0].manhattan_distance(w[1]))
                    .sum();
                let start = route.points[0];
                let end = *route.points.last().ok_or("empty route")?;
                let manhattan = start.manhattan_distance(end);
                assert!(
                    bends <= 4 && route_len <= manhattan + region_perimeter_margin,
                    "{ctx}: '{edge_id}' took excessive detour: bends={bends}, route_len={route_len}, manhattan={manhattan}, margin={region_perimeter_margin}, points={:?}",
                    route.points
                );
                // Ensure route does not wrap over the top AND bottom across the entire region container.
                let min_y = route.points.iter().map(|p| p.y).min().unwrap_or(0);
                let max_y = route.points.iter().map(|p| p.y).max().unwrap_or(0);
                assert!(
                    !(min_y < region_rect.y && max_y > region_rect.bottom()),
                    "{ctx}: '{edge_id}' spanned completely past top and bottom of region container"
                );
            }

            // Determinism check per direction & mode.
            let res_again = layout_page(&doc, "page_main", &opts, &measurer, &|| false)?;
            assert_eq!(
                serde_json::to_string(&res)?,
                serde_json::to_string(&res_again)?,
                "{ctx}: layout output must be deterministic"
            );
        }
    }

    Ok(())
}

#[test]
fn stress_matrix_mixed_directions_multi_account_region_vpc_external_empty_nested_and_collapsed(
) -> TestResult {
    // Mixed container direction (LR page with TB container), Global + Regional + VPC + External,
    // multi-account + multi-region, empty + nested + collapsed boundaries.
    let mut ov = LayoutOverrides::default();
    ov.containers.insert(
        "region_primary".to_string(),
        ContainerLayoutOverride {
            direction: Some(FlowDirection::Tb),
            ..Default::default()
        },
    );
    ov.containers.insert(
        "collapsed_group".to_string(),
        ContainerLayoutOverride {
            collapsed: true,
            ..Default::default()
        },
    );

    let containers = vec![
        make_container(
            "aws_cloud",
            ContainerKind::AwsCloud,
            "AWS Cloud",
            None,
            None,
        ),
        make_container(
            "acct_prod",
            ContainerKind::AwsAccount,
            "Prod Account",
            Some("aws_cloud"),
            None,
        ),
        make_container(
            "acct_sec",
            ContainerKind::AwsAccount,
            "Security Account",
            Some("aws_cloud"),
            None,
        ),
        make_container(
            "region_primary",
            ContainerKind::Region,
            "US East 1",
            Some("acct_prod"),
            Some("us-east-1"),
        ),
        make_container(
            "region_dr",
            ContainerKind::Region,
            "EU West 1",
            Some("acct_sec"),
            Some("eu-west-1"),
        ),
        make_container(
            "vpc_core",
            ContainerKind::Vpc,
            "Core VPC",
            Some("region_primary"),
            None,
        ),
        make_container(
            "priv_sub",
            ContainerKind::PrivateSubnet,
            "Private Subnet",
            Some("vpc_core"),
            None,
        ),
        make_container(
            "empty_vpc",
            ContainerKind::Vpc,
            "Empty Reserve VPC",
            Some("region_dr"),
            None,
        ),
        make_container(
            "collapsed_group",
            ContainerKind::ComponentGroup,
            "Collapsed Pipeline",
            Some("region_primary"),
            None,
        ),
        make_container(
            "ext_zone",
            ContainerKind::ExternalZone,
            "External SaaS",
            None,
            None,
        ),
    ];

    let nodes = vec![
        make_node(
            "ext_client",
            NodeKind::Actor,
            "Partner Client",
            Some("ext_zone"),
        ),
        make_node(
            "iam_global",
            NodeKind::Service,
            "Global IAM",
            Some("acct_prod"),
        ),
        make_node(
            "api_regional",
            NodeKind::Service,
            "Regional API",
            Some("region_primary"),
        ),
        make_node(
            "worker_sub",
            NodeKind::Service,
            "VPC Worker",
            Some("priv_sub"),
        ),
        make_node(
            "dr_replica",
            NodeKind::Service,
            "DR Replica",
            Some("region_dr"),
        ),
        make_node(
            "hidden_step_a",
            NodeKind::Service,
            "Hidden A",
            Some("collapsed_group"),
        ),
        make_node(
            "hidden_step_b",
            NodeKind::Service,
            "Hidden B",
            Some("collapsed_group"),
        ),
    ];

    let edges = vec![
        make_edge("e1", "ext_client", "api_regional", Some("HTTPS Call")),
        make_edge("e2", "api_regional", "iam_global", Some("AssumeRole")),
        make_edge("e3", "api_regional", "worker_sub", Some("Invoke")),
        make_edge("e4", "worker_sub", "dr_replica", Some("Replicate")),
        make_edge("e5", "api_regional", "hidden_step_a", Some("To Collapsed")),
        make_edge("e6", "hidden_step_a", "hidden_step_b", Some("Internal")),
    ];

    let doc = wrap_doc(
        "mixed_boundaries",
        FlowDirection::Lr,
        containers,
        nodes,
        edges,
        ov,
    );
    let res = layout_page(
        &doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;

    assert_clean_geometry(&res, "mixed_boundaries", true)?;
    assert!(res.hidden_ids.contains("hidden_step_a"));
    assert!(res.hidden_ids.contains("hidden_step_b"));
    assert!(res.containers.contains_key("empty_vpc"));
    assert_eq!(res.edges["e5"].effective_to, "collapsed_group");
    assert!(res.containers["aws_cloud"]
        .outer_rect
        .contains_rect(res.containers["acct_prod"].outer_rect));
    assert!(res.containers["acct_prod"]
        .outer_rect
        .contains_rect(res.containers["region_primary"].outer_rect));
    assert!(res.containers["region_primary"]
        .outer_rect
        .contains_rect(res.containers["vpc_core"].outer_rect));
    assert!(res.containers["vpc_core"]
        .outer_rect
        .contains_rect(res.containers["priv_sub"].outer_rect));
    Ok(())
}

#[test]
fn stress_matrix_hub_8_and_16_parallel_self_loop_back_edge_and_tiny_degenerate() -> TestResult {
    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();

    // 1. Hub degree 8+ and degree 16+ (both fan-out and fan-in) + parallel edges + self-loop + back-edge.
    for fan_count in [8usize, 16usize] {
        let mut nodes = vec![make_node("hub", NodeKind::Service, "Central Hub", None)];
        let mut edges = Vec::new();
        for i in 0..fan_count {
            let sid = format!("spoke_{i:02}");
            nodes.push(make_node(
                &sid,
                NodeKind::Service,
                &format!("Spoke {i}"),
                None,
            ));
            edges.push(make_edge(
                &format!("e_out_{i:02}"),
                "hub",
                &sid,
                Some(&format!("Call {i}")),
            ));
        }
        // Self-loop on hub
        edges.push(make_edge("e_self", "hub", "hub", Some("Self Heartbeat")));
        // Parallel edge + back-edge on spoke_00
        edges.push(make_edge(
            "e_parallel",
            "hub",
            "spoke_00",
            Some("Parallel Write"),
        ));
        edges.push(make_edge("e_back", "spoke_00", "hub", Some("Callback")));

        let doc = wrap_doc(
            &format!("hub_{fan_count}"),
            FlowDirection::Lr,
            vec![],
            nodes,
            edges,
            LayoutOverrides::default(),
        );
        let res = layout_page(&doc, "p1", &opts, &measurer, &|| false)?;
        assert_eq!(
            res.quality.hard.node_overlaps, 0,
            "hub_{fan_count} node_overlaps"
        );
        assert_eq!(
            res.quality.hard.containment_violations, 0,
            "hub_{fan_count} containment_violations"
        );
        assert_eq!(
            res.quality.hard.non_finite_or_overflow, 0,
            "hub_{fan_count} non_finite_or_overflow"
        );
        assert_eq!(
            res.quality.missing_visible_edge_labels, 0,
            "hub_{fan_count} missing_visible_edge_labels"
        );
        assert!(res.edges["e_self"].label_rect.is_some());
        assert!(res.edges["e_parallel"].label_rect.is_some());
        assert!(res.edges["e_back"].label_rect.is_some());
    }

    // 2. Tiny / degenerate route (overlapping pinned nodes with 0-length span).
    let mut ov = LayoutOverrides::default();
    ov.nodes.insert(
        "n1".to_string(),
        NodeLayoutOverride {
            x: Some(80.0),
            y: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov.nodes.insert(
        "n2".to_string(),
        NodeLayoutOverride {
            x: Some(80.0),
            y: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );
    let doc_tiny = wrap_doc(
        "tiny_degenerate",
        FlowDirection::Lr,
        vec![],
        vec![
            make_node("n1", NodeKind::Service, "Node One", None),
            make_node("n2", NodeKind::Service, "Node Two", None),
        ],
        vec![make_edge("e_tiny", "n1", "n2", Some("Zero Span"))],
        ov,
    );
    let res_tiny = layout_page(&doc_tiny, "p1", &opts, &measurer, &|| false)?;
    assert_eq!(res_tiny.quality.missing_visible_edge_labels, 0);
    assert!(res_tiny.edges["e_tiny"].label_rect.is_some());
    assert_eq!(res_tiny.edges["e_tiny"].label_lines, vec!["Zero Span"]);
    assert!(res_tiny
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_PINNED_OVERLAP));
    Ok(())
}

#[test]
fn stress_matrix_pinned_overrides_and_infeasible_pins_preserve_manual_precedence() -> TestResult {
    // 1. Feasible pinned node, ports, waypoints, and label offset are preserved faithfully.
    let mut feasible_ov = LayoutOverrides::default();
    feasible_ov.nodes.insert(
        "src".to_string(),
        NodeLayoutOverride {
            x: Some(80.0),
            y: Some(120.0),
            pinned: true,
            ..Default::default()
        },
    );
    feasible_ov.nodes.insert(
        "dst".to_string(),
        NodeLayoutOverride {
            x: Some(360.0),
            y: Some(120.0),
            pinned: true,
            ..Default::default()
        },
    );
    feasible_ov.edges.insert(
        "e_pinned".to_string(),
        EdgeLayoutOverride {
            source_port: Some(PortAnchor {
                side: PortSide::Bottom,
                offset: 0.5,
            }),
            target_port: Some(PortAnchor {
                side: PortSide::Bottom,
                offset: 0.5,
            }),
            waypoints: vec![
                Point2D { x: 112.0, y: 264.0 },
                Point2D { x: 392.0, y: 264.0 },
            ],
            label_offset: Some(Point2D { x: 248.0, y: 248.0 }),
            ..Default::default()
        },
    );
    let feasible_doc = wrap_doc(
        "feasible_pins",
        FlowDirection::Lr,
        vec![],
        vec![
            make_node("src", NodeKind::Service, "Source", None),
            make_node("dst", NodeKind::Service, "Target", None),
        ],
        vec![make_edge("e_pinned", "src", "dst", Some("Pinned Route"))],
        feasible_ov,
    );
    let feasible_res = layout_page(
        &feasible_doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    assert_eq!(feasible_res.nodes["src"].body_rect.x, 80);
    assert_eq!(feasible_res.nodes["src"].body_rect.y, 120);
    assert_eq!(feasible_res.nodes["dst"].body_rect.x, 360);
    assert_eq!(feasible_res.nodes["dst"].body_rect.y, 120);
    assert_eq!(feasible_res.edges["e_pinned"].source_side, PortSide::Bottom);
    assert_eq!(feasible_res.edges["e_pinned"].target_side, PortSide::Bottom);
    assert!(feasible_res.edges["e_pinned"]
        .points
        .iter()
        .any(|p| p.y == 264));
    assert!(feasible_res.edges["e_pinned"].label_rect.is_some());

    // 2. Intentionally infeasible pins (blocker pressed flush against pinned Right port).
    let mut infeasible_ov = LayoutOverrides::default();
    infeasible_ov.nodes.insert(
        "a".to_string(),
        NodeLayoutOverride {
            x: Some(40.0),
            y: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );
    infeasible_ov.nodes.insert(
        "blocker".to_string(),
        NodeLayoutOverride {
            x: Some(104.0),
            y: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );
    infeasible_ov.nodes.insert(
        "b".to_string(),
        NodeLayoutOverride {
            x: Some(320.0),
            y: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );
    infeasible_ov.edges.insert(
        "e_blocked".to_string(),
        EdgeLayoutOverride {
            source_port: Some(PortAnchor {
                side: PortSide::Right,
                offset: 0.5,
            }),
            target_port: Some(PortAnchor {
                side: PortSide::Left,
                offset: 0.5,
            }),
            ..Default::default()
        },
    );
    let infeasible_doc = wrap_doc(
        "infeasible_pins",
        FlowDirection::Lr,
        vec![],
        vec![
            make_node("a", NodeKind::Service, "A", None),
            make_node("blocker", NodeKind::Service, "Blocker", None),
            make_node("b", NodeKind::Service, "B", None),
        ],
        vec![make_edge("e_blocked", "a", "b", Some("Forced"))],
        infeasible_ov,
    );
    let infeasible_res = layout_page(
        &infeasible_doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    // Manual pins preserved verbatim.
    assert_eq!(infeasible_res.nodes["a"].body_rect.x, 40);
    assert_eq!(infeasible_res.nodes["blocker"].body_rect.x, 104);
    assert_eq!(
        infeasible_res.edges["e_blocked"].source_side,
        PortSide::Right
    );
    assert_eq!(
        infeasible_res.edges["e_blocked"].target_side,
        PortSide::Left
    );
    assert!(infeasible_res
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_INFEASIBLE_MANUAL_PIN));
    Ok(())
}

#[test]
fn stress_matrix_5000_edges_respects_check_cap_and_cancellation() -> TestResult {
    let mut nodes = Vec::with_capacity(120);
    for i in 0..120 {
        nodes.push(make_node(
            &format!("n{i:03}"),
            NodeKind::Service,
            &format!("Svc {i}"),
            None,
        ));
    }
    let mut edges = Vec::with_capacity(5_000);
    for e in 0..5_000 {
        let tier = (e % 3) * 30;
        let u = tier + (e / 3) % 30;
        let v = (tier + 30) + ((e / 90) + (e % 7)) % 30;
        edges.push(make_edge(
            &format!("e{e:04}"),
            &format!("n{u:03}"),
            &format!("n{v:03}"),
            Some(&format!("Flow {e}")),
        ));
    }

    let ov = LayoutOverrides {
        theme: Some(LayoutTheme {
            preset: ThemePreset::AwsOfficial,
            edge_routing: EdgeRoutingStyle::Straight,
            node_display: NodeDisplayMode::Icon,
        }),
        ..Default::default()
    };
    let doc = wrap_doc(
        "stress_5000_dqa5",
        FlowDirection::Lr,
        vec![],
        nodes,
        edges,
        ov,
    );
    let opts = LayoutOptions {
        limits: LayoutLimits {
            max_edges: 10_000,
            ..LayoutLimits::default()
        },
        ..LayoutOptions::default()
    };

    let res = layout_page(&doc, "p1", &opts, &ApproxTextMeasurer, &|| false)?;
    assert_eq!(res.edges.len(), 5_000);
    assert!(
        res.quality.label_search_checks <= 1_000_000,
        "checks {} exceeded 1,000,000 cap",
        res.quality.label_search_checks
    );
    assert!(res.quality.label_search_budget_exhausted);
    assert_eq!(res.quality.missing_visible_edge_labels, 0);
    assert!(res
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_LABEL_SEARCH_BUDGET_EXHAUSTED));

    let counter = AtomicUsize::new(0);
    let cancel_after_12 = || counter.fetch_add(1, Ordering::Relaxed) >= 12;
    let cancelled = layout_page(&doc, "p1", &opts, &ApproxTextMeasurer, &cancel_after_12);
    assert!(matches!(cancelled, Err(LayoutError::Cancelled)));
    Ok(())
}
