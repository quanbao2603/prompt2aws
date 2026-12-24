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
    layout_page, ApproxTextMeasurer, IntPoint, IntRect, LayoutError, LayoutLimits, LayoutOptions,
    Segment, LAYOUT_ENGINE_VERSION,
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

fn polyline_crosses_rect_interior(points: &[IntPoint], rect: IntRect) -> bool {
    points
        .windows(2)
        .any(|w| Segment::new(w[0], w[1]).orthogonal_intersects_rect_interior(rect))
}

fn facing_corridor(a: IntRect, b: IntRect) -> Option<IntRect> {
    let (left, right) = if a.x <= b.x { (a, b) } else { (b, a) };
    let gap_x = right.x.saturating_sub(left.right());
    if gap_x > 0 {
        let y_top = a.y.min(b.y);
        let y_bot = a.bottom().max(b.bottom());
        return Some(IntRect::new(
            left.right(),
            y_top,
            gap_x,
            y_bot.saturating_sub(y_top),
        ));
    }
    None
}

#[test]
fn backward_external_caller_routes_outside_unrelated_containers_and_avoids_corridor_labels(
) -> TestResult {
    let measurer = ApproxTextMeasurer;

    let build_doc = |with_aws_cloud: bool, ov: LayoutOverrides| {
        let group_parent = if with_aws_cloud {
            Some("aws_cloud")
        } else {
            None
        };
        let mut containers = Vec::new();
        if with_aws_cloud {
            containers.push(make_container(
                "aws_cloud",
                ContainerKind::AwsCloud,
                "AWS Cloud",
                None,
                None,
            ));
        }
        containers.extend([
            make_container(
                "ingestion",
                ContainerKind::ComponentGroup,
                "Ingestion",
                group_parent,
                None,
            ),
            make_container(
                "observability",
                ContainerKind::ComponentGroup,
                "Observability & Events",
                group_parent,
                None,
            ),
            make_container(
                "orchestration",
                ContainerKind::ComponentGroup,
                "Orchestration & Inference",
                group_parent,
                None,
            ),
            make_container(
                "external_zone",
                ContainerKind::ExternalZone,
                "External / Human",
                None,
                None,
            ),
        ]);
        wrap_doc(
            "backward_external_caller",
            FlowDirection::Lr,
            containers,
            vec![
                make_node(
                    "demo_lambda",
                    NodeKind::Service,
                    "Demo Lambda",
                    Some("ingestion"),
                ),
                make_node(
                    "eventbridge_rule",
                    NodeKind::Service,
                    "EventBridge Rule",
                    Some("observability"),
                ),
                make_node(
                    "orchestrator_lambda",
                    NodeKind::Service,
                    "Orchestrator Lambda",
                    Some("orchestration"),
                ),
                make_node(
                    "test_caller",
                    NodeKind::Actor,
                    "Test Caller",
                    Some("external_zone"),
                ),
                make_node(
                    "github",
                    NodeKind::ExternalSystem,
                    "GitHub Repository",
                    Some("external_zone"),
                ),
            ],
            vec![
                make_edge(
                    "e_demo_eb",
                    "demo_lambda",
                    "eventbridge_rule",
                    Some("Error event"),
                ),
                make_edge(
                    "e_eb_orch",
                    "eventbridge_rule",
                    "orchestrator_lambda",
                    Some("Invoke target"),
                ),
                make_edge(
                    "e_orch_gh_read",
                    "orchestrator_lambda",
                    "github",
                    Some("Read allowlist"),
                ),
                make_edge(
                    "e_orch_gh_pr",
                    "orchestrator_lambda",
                    "github",
                    Some("Open PR"),
                ),
                make_edge(
                    "e_caller_demo",
                    "test_caller",
                    "demo_lambda",
                    Some("Invoke"),
                ),
            ],
            ov,
        )
    };

    // 1. Unpinned auto-layout (AWS Cloud left, External / Human right) + 2. Pinned horizontal-row
    //    case forcing Left->Right entry ports directly across two unrelated middle containers.
    let mut ov_pinned = LayoutOverrides::default();
    ov_pinned.containers.insert(
        "ingestion".to_string(),
        ContainerLayoutOverride {
            x: Some(40.0),
            y: Some(144.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_pinned.containers.insert(
        "observability".to_string(),
        ContainerLayoutOverride {
            x: Some(280.0),
            y: Some(144.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_pinned.containers.insert(
        "orchestration".to_string(),
        ContainerLayoutOverride {
            x: Some(560.0),
            y: Some(144.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_pinned.containers.insert(
        "external_zone".to_string(),
        ContainerLayoutOverride {
            x: Some(864.0),
            y: Some(144.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_pinned.nodes.insert(
        "demo_lambda".to_string(),
        NodeLayoutOverride {
            x: Some(80.0),
            y: Some(192.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_pinned.nodes.insert(
        "eventbridge_rule".to_string(),
        NodeLayoutOverride {
            x: Some(344.0),
            y: Some(192.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_pinned.nodes.insert(
        "orchestrator_lambda".to_string(),
        NodeLayoutOverride {
            x: Some(624.0),
            y: Some(192.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_pinned.nodes.insert(
        "test_caller".to_string(),
        NodeLayoutOverride {
            x: Some(928.0),
            y: Some(192.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_pinned.nodes.insert(
        "github".to_string(),
        NodeLayoutOverride {
            x: Some(928.0),
            y: Some(320.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_pinned.edges.insert(
        "e_caller_demo".to_string(),
        EdgeLayoutOverride {
            source_port: Some(PortAnchor {
                side: PortSide::Left,
                offset: 0.5,
            }),
            target_port: Some(PortAnchor {
                side: PortSide::Right,
                offset: 0.5,
            }),
            ..Default::default()
        },
    );

    for (label, with_aws_cloud, ov) in [
        ("auto_layout", true, LayoutOverrides::default()),
        ("pinned_horizontal", false, ov_pinned),
    ] {
        let doc = build_doc(with_aws_cloud, ov);
        let res = layout_page(&doc, "p1", &LayoutOptions::default(), &measurer, &|| false)?;
        assert_clean_geometry(&res, label, true)?;
        assert!(
            res.nodes["test_caller"].body_rect.x > res.nodes["demo_lambda"].body_rect.right(),
            "{label}: expected Test Caller to sit right of Demo Lambda"
        );

        let invoke_route = &res.edges["e_caller_demo"];
        let obs_rect = res.containers["observability"].outer_rect;
        let orch_rect = res.containers["orchestration"].outer_rect;
        assert!(
            !polyline_crosses_rect_interior(&invoke_route.points, obs_rect),
            "{label}: backward Invoke route sliced through Observability {obs_rect:?}: {:?}",
            invoke_route.points
        );
        assert!(
            !polyline_crosses_rect_interior(&invoke_route.points, orch_rect),
            "{label}: backward Invoke route sliced through Orchestration {orch_rect:?}: {:?}",
            invoke_route.points
        );

        let r_invoke = invoke_route.label_rect.ok_or("missing Invoke label_rect")?;
        let r_target = res.edges["e_eb_orch"]
            .label_rect
            .ok_or("missing Invoke target label_rect")?;
        let padded_invoke = r_invoke.inflate_checked(6, 6, 1_000_000)?;
        assert!(
            !padded_invoke.intersects_strict(r_target),
            "{label}: Invoke {r_invoke:?} did not maintain >=6px gap from Invoke target {r_target:?}"
        );
        if let Some(corridor) = facing_corridor(
            res.nodes["eventbridge_rule"].body_rect,
            res.nodes["orchestrator_lambda"].body_rect,
        ) {
            assert!(
                !r_invoke.intersects_strict(corridor),
                "{label}: Invoke {r_invoke:?} intruded into EventBridge->Orchestrator corridor {corridor:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn antiparallel_read_and_write_edges_get_distinct_routes_and_separated_labels() -> TestResult {
    let measurer = ApproxTextMeasurer;

    let build_antiparallel_doc = |ov: LayoutOverrides| {
        wrap_doc(
            "antiparallel_edges",
            FlowDirection::Lr,
            vec![],
            vec![
                make_node(
                    "orchestrator",
                    NodeKind::Service,
                    "Orchestrator Lambda",
                    None,
                ),
                make_node(
                    "github",
                    NodeKind::ExternalSystem,
                    "GitHub Repository",
                    None,
                ),
            ],
            vec![
                make_edge(
                    "e_read",
                    "orchestrator",
                    "github",
                    Some("Read allowlist files"),
                ),
                make_edge(
                    "e_write",
                    "github",
                    "orchestrator",
                    Some("Branch + commit + PR"),
                ),
            ],
            ov,
        )
    };

    // 1. Default auto-ports + 2. Forced horizontal opposing ports on same faces.
    let mut ov_same_faces = LayoutOverrides::default();
    ov_same_faces.nodes.insert(
        "orchestrator".to_string(),
        NodeLayoutOverride {
            x: Some(80.0),
            y: Some(160.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_same_faces.nodes.insert(
        "github".to_string(),
        NodeLayoutOverride {
            x: Some(400.0),
            y: Some(160.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_same_faces.edges.insert(
        "e_read".to_string(),
        EdgeLayoutOverride {
            source_port: Some(PortAnchor {
                side: PortSide::Right,
                offset: 0.25,
            }),
            target_port: Some(PortAnchor {
                side: PortSide::Left,
                offset: 0.25,
            }),
            ..Default::default()
        },
    );
    ov_same_faces.edges.insert(
        "e_write".to_string(),
        EdgeLayoutOverride {
            source_port: Some(PortAnchor {
                side: PortSide::Left,
                offset: 0.75,
            }),
            target_port: Some(PortAnchor {
                side: PortSide::Right,
                offset: 0.75,
            }),
            ..Default::default()
        },
    );

    for (label, ov) in [
        ("auto_antiparallel", LayoutOverrides::default()),
        ("same_face_antiparallel", ov_same_faces),
    ] {
        let doc = build_antiparallel_doc(ov);
        let res = layout_page(&doc, "p1", &LayoutOptions::default(), &measurer, &|| false)?;
        assert_clean_geometry(&res, label, true)?;

        let r_read = &res.edges["e_read"];
        let r_write = &res.edges["e_write"];
        assert_ne!(
            r_read.points, r_write.points,
            "{label}: anti-parallel routes must remain distinct"
        );
        for wa in r_read.points.windows(2) {
            let sa = Segment::new(wa[0], wa[1]);
            for wb in r_write.points.windows(2) {
                let sb = Segment::new(wb[0], wb[1]);
                assert!(
                    !sa.collinear_overlaps(sb),
                    "{label}: anti-parallel segments overlapped collinearly: {sa:?} vs {sb:?}"
                );
            }
        }

        let lr_read = r_read.label_rect.ok_or("missing e_read label_rect")?;
        let lr_write = r_write.label_rect.ok_or("missing e_write label_rect")?;
        let padded_read = lr_read.inflate_checked(6, 6, 1_000_000)?;
        assert!(
            !padded_read.intersects_strict(lr_write),
            "{label}: anti-parallel label_rects stacked too close: {lr_read:?} vs {lr_write:?}"
        );
    }
    Ok(())
}

#[test]
fn u6_fanout_prefers_horizontal_target_approaching_segment_for_bedrock_label() -> TestResult {
    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();

    // 1. Unpinned fan-out: Orchestrator Lambda -> {Amazon Bedrock ("Structured prompt"), SSM Parameter Store ("Read token")}
    //    with Bedrock above SSM.
    let build_fanout_doc = |ov: LayoutOverrides| {
        wrap_doc(
            "u6_fanout_bedrock_ssm",
            FlowDirection::Lr,
            vec![],
            vec![
                make_node(
                    "orchestrator",
                    NodeKind::Service,
                    "Orchestrator Lambda",
                    None,
                ),
                make_node("bedrock", NodeKind::Service, "Amazon Bedrock", None),
                make_node("ssm", NodeKind::Service, "SSM Parameter Store", None),
            ],
            vec![
                make_edge(
                    "e_bedrock",
                    "orchestrator",
                    "bedrock",
                    Some("Structured prompt"),
                ),
                make_edge("e_ssm", "orchestrator", "ssm", Some("Read token")),
            ],
            ov,
        )
    };

    let auto_res = layout_page(
        &build_fanout_doc(LayoutOverrides::default()),
        "p1",
        &opts,
        &measurer,
        &|| false,
    )?;
    assert_clean_geometry(&auto_res, "u6_auto_fanout", true)?;
    let auto_bedrock_body = auto_res.nodes["bedrock"].body_rect;
    let auto_ssm_body = auto_res.nodes["ssm"].body_rect;
    assert!(
        auto_bedrock_body.y < auto_ssm_body.y,
        "expected Amazon Bedrock above SSM Parameter Store"
    );
    let auto_bedrock_lbl = auto_res.edges["e_bedrock"]
        .label_rect
        .ok_or("missing auto Structured prompt label_rect")?;
    let auto_ssm_lbl = auto_res.edges["e_ssm"]
        .label_rect
        .ok_or("missing auto Read token label_rect")?;
    assert!(
        auto_ssm_lbl.y >= auto_bedrock_lbl.bottom(),
        "auto fanout: Structured prompt ({auto_bedrock_lbl:?}) must stay cleanly above Read token ({auto_ssm_lbl:?})"
    );

    // 2. Multi-segment fan-out where vertical riser is longer than the horizontal target-approaching
    //    segment into Bedrock: U6 must choose the horizontal target-approaching segment over the
    //    vertical riser (and over the early trunk), keeping Structured prompt beside Bedrock's
    //    entry segment and vertically clear above Read token.
    let mut ov_zbend = LayoutOverrides::default();
    ov_zbend.nodes.insert(
        "orchestrator".to_string(),
        NodeLayoutOverride {
            x: Some(80.0),
            y: Some(224.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_zbend.nodes.insert(
        "bedrock".to_string(),
        NodeLayoutOverride {
            x: Some(320.0),
            y: Some(48.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_zbend.nodes.insert(
        "ssm".to_string(),
        NodeLayoutOverride {
            x: Some(320.0),
            y: Some(224.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_zbend.edges.insert(
        "e_bedrock".to_string(),
        EdgeLayoutOverride {
            source_port: Some(PortAnchor {
                side: PortSide::Right,
                offset: 0.25,
            }),
            target_port: Some(PortAnchor {
                side: PortSide::Left,
                offset: 0.5,
            }),
            waypoints: vec![Point2D { x: 160.0, y: 80.0 }],
            ..Default::default()
        },
    );
    ov_zbend.edges.insert(
        "e_ssm".to_string(),
        EdgeLayoutOverride {
            source_port: Some(PortAnchor {
                side: PortSide::Right,
                offset: 0.75,
            }),
            target_port: Some(PortAnchor {
                side: PortSide::Left,
                offset: 0.5,
            }),
            ..Default::default()
        },
    );

    let zbend_res = layout_page(&build_fanout_doc(ov_zbend), "p1", &opts, &measurer, &|| {
        false
    })?;
    assert_clean_geometry(&zbend_res, "u6_zbend_fanout", true)?;
    let bedrock_route = &zbend_res.edges["e_bedrock"];
    let last_seg = bedrock_route
        .points
        .windows(2)
        .last()
        .map(|w| Segment::new(w[0], w[1]))
        .ok_or("e_bedrock missing target-approaching segment")?;
    assert!(
        last_seg.is_horizontal(),
        "expected horizontal target-approaching segment into Bedrock, got {:?}",
        bedrock_route.points
    );
    let bedrock_lbl = bedrock_route
        .label_rect
        .ok_or("missing zbend Structured prompt label_rect")?;
    let ssm_lbl = zbend_res.edges["e_ssm"]
        .label_rect
        .ok_or("missing zbend Read token label_rect")?;
    let seg_min_x = last_seg.a.x.min(last_seg.b.x);
    let seg_max_x = last_seg.a.x.max(last_seg.b.x);
    assert!(
        bedrock_lbl.x >= seg_min_x && bedrock_lbl.right() <= seg_max_x,
        "Structured prompt ({bedrock_lbl:?}) must lie horizontally along target segment {last_seg:?}"
    );
    let seg_y = last_seg.a.y;
    let vertical_gap_to_seg = if bedrock_lbl.bottom() <= seg_y {
        seg_y - bedrock_lbl.bottom()
    } else if bedrock_lbl.y >= seg_y {
        bedrock_lbl.y - seg_y
    } else {
        i32::MAX
    };
    assert!(
        vertical_gap_to_seg <= 12,
        "Structured prompt ({bedrock_lbl:?}) must sit adjacent to target horizontal segment y={seg_y}"
    );
    assert!(
        ssm_lbl.y >= bedrock_lbl.bottom(),
        "Structured prompt ({bedrock_lbl:?}) must maintain vertical clearance above Read token ({ssm_lbl:?})"
    );

    // 3. Equal-length early trunk vs target-approaching horizontal segment: EARLY_TRUNK_PENALTY
    //    must steer "Structured prompt" onto `last_seg_idx` (entering Bedrock), away from Read token.
    let mut ov_early_vs_late = LayoutOverrides::default();
    ov_early_vs_late.nodes.insert(
        "orchestrator".to_string(),
        NodeLayoutOverride {
            x: Some(80.0),
            y: Some(224.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_early_vs_late.nodes.insert(
        "bedrock".to_string(),
        NodeLayoutOverride {
            x: Some(464.0),
            y: Some(48.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_early_vs_late.nodes.insert(
        "ssm".to_string(),
        NodeLayoutOverride {
            x: Some(464.0),
            y: Some(224.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_early_vs_late.edges.insert(
        "e_bedrock".to_string(),
        EdgeLayoutOverride {
            source_port: Some(PortAnchor {
                side: PortSide::Right,
                offset: 0.25,
            }),
            target_port: Some(PortAnchor {
                side: PortSide::Left,
                offset: 0.5,
            }),
            waypoints: vec![
                Point2D { x: 304.0, y: 242.0 },
                Point2D { x: 304.0, y: 80.0 },
            ],
            ..Default::default()
        },
    );
    ov_early_vs_late.edges.insert(
        "e_ssm".to_string(),
        EdgeLayoutOverride {
            source_port: Some(PortAnchor {
                side: PortSide::Right,
                offset: 0.75,
            }),
            target_port: Some(PortAnchor {
                side: PortSide::Left,
                offset: 0.5,
            }),
            ..Default::default()
        },
    );
    let early_late_res = layout_page(
        &build_fanout_doc(ov_early_vs_late),
        "p1",
        &opts,
        &measurer,
        &|| false,
    )?;
    assert_clean_geometry(&early_late_res, "u6_early_vs_late", true)?;
    let late_route = &early_late_res.edges["e_bedrock"];
    let late_last_seg = late_route
        .points
        .windows(2)
        .last()
        .map(|w| Segment::new(w[0], w[1]))
        .ok_or("missing late last_seg")?;
    let late_bedrock_lbl = late_route
        .label_rect
        .ok_or("missing late Structured prompt label_rect")?;
    let late_ssm_lbl = early_late_res.edges["e_ssm"]
        .label_rect
        .ok_or("missing late Read token label_rect")?;
    assert!(
        late_bedrock_lbl.x >= late_last_seg.a.x.min(late_last_seg.b.x)
            && late_bedrock_lbl.right() <= late_last_seg.a.x.max(late_last_seg.b.x),
        "Structured prompt ({late_bedrock_lbl:?}) must prefer target horizontal segment {late_last_seg:?} over early trunk"
    );
    assert!(
        late_ssm_lbl.y >= late_bedrock_lbl.bottom(),
        "late target segment label ({late_bedrock_lbl:?}) must stay vertically clear of Read token ({late_ssm_lbl:?})"
    );
    Ok(())
}

#[test]
fn u6_edge_label_changes_never_alter_golden_route_points() -> TestResult {
    #[derive(serde::Deserialize)]
    struct SnapEdge {
        points: Vec<IntPoint>,
    }
    #[derive(serde::Deserialize)]
    struct SnapResult {
        edges: BTreeMap<String, SnapEdge>,
    }
    #[derive(serde::Deserialize)]
    struct SnapEnvelope {
        result: SnapResult,
    }

    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();

    // 1. Full 27-edge multi-segment verification against golden baseline `aws-workload-discovery.layout.json`.
    let aws_yaml = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    let aws_snap: SnapEnvelope = serde_json::from_str(include_str!(
        "../../../fixtures/layout/aws-workload-discovery.layout.json"
    ))?;
    let aws_doc = parse_yaml(aws_yaml)?;
    let aws_res = layout_page(&aws_doc, "page_main", &opts, &measurer, &|| false)?;
    assert_eq!(aws_res.edges.len(), aws_snap.result.edges.len());
    for (eid, expected_edge) in &aws_snap.result.edges {
        assert_eq!(
            aws_res.edges[eid].points, expected_edge.points,
            "aws-workload-discovery edge '{eid}' route.points changed"
        );
    }
    // Explicit baseline spot-checks on multi-segment cross-container routes.
    assert_eq!(
        aws_res.edges["e01"].points,
        vec![
            IntPoint::new(72, 680),
            IntPoint::new(160, 680),
            IntPoint::new(160, 1080),
            IntPoint::new(228, 1080),
        ]
    );
    assert_eq!(
        aws_res.edges["e09"].points,
        vec![
            IntPoint::new(488, 1088),
            IntPoint::new(576, 1088),
            IntPoint::new(576, 1256),
            IntPoint::new(1584, 1256),
        ]
    );
    // Straight same-axis pairs eliminated 3-segment hooks (e02, e10, e20, e21, e25).
    assert_eq!(
        aws_res.edges["e02"].points,
        vec![IntPoint::new(292, 1072), IntPoint::new(424, 1072)]
    );
    // Multi-segment cross-container routes keep source/target endpoints attached.
    assert_eq!(
        aws_res.edges["e11"].points.first(),
        Some(&IntPoint::new(828, 1080))
    );
    assert_eq!(
        aws_res.edges["e24"].points.first(),
        Some(&IntPoint::new(1584, 640))
    );
    assert_eq!(
        aws_res.edges["e27"].points.first(),
        Some(&IntPoint::new(932, 440))
    );
    assert_eq!(
        aws_res.edges["e27"].points.last(),
        Some(&IntPoint::new(1892, 640))
    );

    // 2. Golden labeled fixture `logical-architecture.p2a.yaml`:
    //    byte-identical routes vs golden baseline, plus stripping edge labels leaves route.points unchanged.
    let logical_yaml = include_str!("../../../fixtures/schema/logical-architecture.p2a.yaml");
    let logical_doc = parse_yaml(logical_yaml)?;
    let logical_res = layout_page(&logical_doc, "page_logical", &opts, &measurer, &|| false)?;
    assert_eq!(
        logical_res.edges["e_cust_api"].points,
        vec![IntPoint::new(80, 160), IntPoint::new(192, 160)]
    );
    assert_eq!(
        logical_res.edges["e_api_db"].points,
        vec![
            IntPoint::new(256, 184),
            IntPoint::new(304, 184),
            IntPoint::new(304, 224),
            IntPoint::new(352, 224),
        ]
    );
    assert_eq!(
        logical_res.edges["e_api_queue"].points,
        vec![
            IntPoint::new(256, 152),
            IntPoint::new(304, 152),
            IntPoint::new(304, 128),
            IntPoint::new(352, 128),
        ]
    );
    assert_eq!(
        logical_res.edges["e_api_pay"].points,
        vec![IntPoint::new(256, 168), IntPoint::new(584, 168)]
    );
    for eid in ["e_api_db", "e_api_queue"] {
        let pts = &logical_res.edges[eid].points;
        assert_eq!(
            pts.len(),
            4,
            "{eid} must be a clean 4-point centered Z-route"
        );
        let first_seg = Segment::new(pts[0], pts[1]).length();
        let last_seg = Segment::new(pts[pts.len() - 2], pts[pts.len() - 1]).length();
        assert!(
            first_seg >= 24 && last_seg >= 24,
            "{eid} stubs too short: {first_seg}, {last_seg}"
        );
    }

    let mut logical_no_labels = logical_doc.clone();
    for edge in &mut logical_no_labels.pages[0].topology.edges {
        edge.label = None;
    }
    let stripped_res = layout_page(
        &logical_no_labels,
        "page_logical",
        &opts,
        &measurer,
        &|| false,
    )?;
    for eid in ["e_cust_api", "e_api_db", "e_api_queue", "e_api_pay"] {
        assert_eq!(
            logical_res.edges[eid].points, stripped_res.edges[eid].points,
            "stripping edge labels must not alter route.points for '{eid}'"
        );
    }
    Ok(())
}
