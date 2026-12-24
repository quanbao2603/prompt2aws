//! DQA-3 comprehensive verification suite:
//! - Bounded edge-label wrapping & Unicode NFC/NFD/ZWJ/CJK/control-char safety
//! - Short/degenerate route label preservation (no vanishing labels)
//! - Annotation routing obstacles & page bounds inclusion
//! - 5,000-edge bounded search cap (`<= 1,000,000` checks) & mid-search cancellation
//! - Infeasible manual pin diagnostics with override preservation
//! - 4-direction smart port selection + `Orchestrator -> GitHub` no-detour
//! - `icon_defaults` vs `card_defaults` adaptive spacing, `LayoutMetrics` validation, clamp-after-snap
//! - Backward-compatible serde deserialization of `LayoutQualityMetrics`

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use p2a_layout::codes;
use p2a_layout::geometry::snap_up_to_grid;
use p2a_layout::{
    grapheme_clusters, layout_page, wrap_edge_label_bounded, wrap_text, ApproxTextMeasurer,
    LayoutError, LayoutLimits, LayoutMetrics, LayoutOptions, LayoutQualityMetrics, RouteOrigin,
    TextMeasurer, EDGE_LABEL_FONT_SIZE, EDGE_LABEL_LINE_HEIGHT, EDGE_LABEL_MAX_CONTENT_WIDTH,
    EDGE_LABEL_MAX_LINES, LAYOUT_ENGINE_VERSION,
};
use p2a_schema::layout::{
    AnnotationLayoutOverride, ContainerLayoutOverride, EdgeLayoutOverride, EdgeRoutingStyle,
    LayoutOverrides, LayoutTheme, NodeDisplayMode, NodeLayoutOverride, Point2D, PortAnchor,
    PortSide, ThemePreset,
};
use p2a_schema::{
    parse_yaml, Annotation, AnnotationKind, ArchitectureDocument, ArchitecturePage, Container,
    ContainerKind, DocumentMeta, Edge, EdgeDirection, FlowDirection, Node, NodeKind, Topology,
    CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn make_node(id: &str, label: &str, parent: Option<&str>) -> Node {
    Node {
        id: id.to_string(),
        kind: NodeKind::Service,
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
    annotations: Vec<Annotation>,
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
                annotations,
            },
            layout_overrides,
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: BTreeMap::new(),
    }
}

#[test]
fn edge_label_bounded_wrap_preserves_unicode_combining_zwj_cjk_and_keeps_node_wrap_intact(
) -> TestResult {
    let measurer = ApproxTextMeasurer;

    // 1. NFD Vietnamese combining marks & ZWJ emoji sequences must never be split mid-cluster.
    let nfd = "Đo\u{0323}c ca\u{0302}\u{0301}u hi\u{0300}nh tham so\u{0302}\u{0301} he\u{0323}\u{0302} tho\u{0302}\u{0301}ng ba\u{0309}o ma\u{0323}t va\u{0300} kie\u{0302}\u{0309}m tra ti\u{0301}nh toa\u{0300}n ve\u{0323}n du\u{031B}\u{0303} lie\u{0323}\u{0302}u ra\u{0302}\u{0301}t da\u{0300}i";
    let zwj_unit = "👨\u{200D}👩\u{200D}👧\u{200D}👦👩\u{200D}💻🏳\u{FE0F}\u{200D}🌈";
    let zwj = zwj_unit.repeat(10);
    let cjk = "読み取り専用パラメータ検証および自動修復ワークフロー実行ログ記録処理";
    let unbroken =
        "VeryLongUnbrokenServiceIdentifierTokenWithoutAnySpacesAtAll1234567890ABCDEFGHIJK";
    let ctrl_multiline = "Line1\x00\x07\tPart\r\nLine2\nLine3Extra";

    for sample in [nfd, zwj.as_str(), cjk, unbroken, ctrl_multiline] {
        let w = wrap_edge_label_bounded(
            sample,
            EDGE_LABEL_MAX_CONTENT_WIDTH,
            EDGE_LABEL_FONT_SIZE,
            EDGE_LABEL_LINE_HEIGHT,
            EDGE_LABEL_MAX_LINES,
            &measurer,
        );
        assert!(!w.lines.is_empty());
        assert!(w.lines.len() <= EDGE_LABEL_MAX_LINES);
        assert!(w.content_width <= EDGE_LABEL_MAX_CONTENT_WIDTH);
        assert!(w.truncated, "expected truncation for sample: {sample}");
        assert!(w.lines.last().is_some_and(|l| l.ends_with('…')));

        // Every line must have valid intact grapheme clusters (never orphan combining mark or trailing ZWJ).
        for line in &w.lines {
            assert!(!line.contains('\x00') && !line.contains('\x07'));
            let clusters = grapheme_clusters(line);
            for cl in clusters {
                assert!(
                    !cl.ends_with('\u{200D}'),
                    "ZWJ must never be stranded at end of cluster: {cl:?}"
                );
                let first_ch = cl.chars().next().ok_or("empty cluster")?;
                assert!(
                    !('\u{0300}'..='\u{036F}').contains(&first_ch),
                    "combining mark must never start a cluster: {cl:?}"
                );
            }
        }
    }

    // 2. End-to-end layout emits LAYOUT_EDGE_LABEL_TRUNCATED and outer chip <= 168px on grid 8.
    let doc = wrap_doc(
        "edge_trunc",
        FlowDirection::Lr,
        vec![],
        vec![make_node("a", "A", None), make_node("b", "B", None)],
        vec![make_edge("e1", "a", "b", Some(nfd))],
        vec![],
        LayoutOverrides::default(),
    );
    let res = layout_page(&doc, "p1", &LayoutOptions::default(), &measurer, &|| false)?;
    assert_eq!(res.layout_version, LAYOUT_ENGINE_VERSION);
    assert!(res.edges["e1"].label_truncated);
    assert!(res.edges["e1"].label_lines.len() <= 2);
    let lr = res.edges["e1"].label_rect.ok_or("missing label_rect")?;
    assert!(lr.w <= 168, "outer chip width {} exceeded 168", lr.w);
    assert_eq!(res.quality.truncated_edge_labels, 1);
    assert_eq!(res.quality.missing_visible_edge_labels, 0);
    assert!(res
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_EDGE_LABEL_TRUNCATED));

    // 3. Node `wrap_text` (ADR-001 D8) remains intact and widens without truncation.
    let node_wrapped = wrap_text(unbroken, 80, 12, 16, 4, &measurer);
    assert!(node_wrapped.widened);
    assert_eq!(node_wrapped.lines.concat(), unbroken);
    Ok(())
}

#[test]
fn short_and_degenerate_routes_never_drop_visible_edge_labels() -> TestResult {
    let mut ov = LayoutOverrides::default();
    ov.nodes.insert(
        "a".to_string(),
        NodeLayoutOverride {
            x: Some(40.0),
            y: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov.nodes.insert(
        "b".to_string(),
        NodeLayoutOverride {
            x: Some(112.0), // Only 8px gap from a.right() = 104!
            y: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov.nodes.insert(
        "c".to_string(),
        NodeLayoutOverride {
            x: Some(112.0), // Exact overlap / 0-length degenerate route with b!
            y: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );

    let doc = wrap_doc(
        "short_routes",
        FlowDirection::Lr,
        vec![],
        vec![
            make_node("a", "A", None),
            make_node("b", "B", None),
            make_node("c", "C", None),
        ],
        vec![
            make_edge("e_short", "a", "b", Some("Tiny")),
            make_edge("e_zero", "b", "c", Some("ZeroLen")),
        ],
        vec![],
        ov,
    );
    let res = layout_page(
        &doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    assert_eq!(res.quality.missing_visible_edge_labels, 0);
    assert!(res.edges["e_short"].label_rect.is_some());
    assert_eq!(res.edges["e_short"].label_lines, vec!["Tiny"]);
    assert!(res.edges["e_zero"].label_rect.is_some());
    assert_eq!(res.edges["e_zero"].label_lines, vec!["ZeroLen"]);
    Ok(())
}

#[test]
fn annotations_are_routing_obstacles_and_bounds_cover_chips_annotations_and_waypoints() -> TestResult
{
    let mut ov = LayoutOverrides::default();
    ov.nodes.insert(
        "a".to_string(),
        NodeLayoutOverride {
            x: Some(40.0),
            y: Some(160.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov.nodes.insert(
        "b".to_string(),
        NodeLayoutOverride {
            x: Some(400.0),
            y: Some(160.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov.annotations.insert(
        "blocker_note".to_string(),
        AnnotationLayoutOverride {
            x: Some(180.0),
            y: Some(152.0),
            w: Some(120.0),
            h: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov.edges.insert(
        "e_wp".to_string(),
        EdgeLayoutOverride {
            waypoints: vec![Point2D { x: 240.0, y: 40.0 }],
            ..Default::default()
        },
    );

    let doc = wrap_doc(
        "ann_obstacles",
        FlowDirection::Lr,
        vec![],
        vec![make_node("a", "A", None), make_node("b", "B", None)],
        vec![
            make_edge("e_auto", "a", "b", Some("Auto Route Label")),
            make_edge("e_wp", "a", "b", Some("Pinned WP Label")),
        ],
        vec![Annotation {
            id: "blocker_note".to_string(),
            kind: p2a_schema::AnnotationKind::Callout,
            text: "Blocking note".to_string(),
            parent: None,
            attach_to: None,
        }],
        ov,
    );

    let res = layout_page(
        &doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let ann_rect = res.annotations["blocker_note"].rect;
    // Auto wire must avoid the annotation interior.
    for w in res.edges["e_auto"].points.windows(2) {
        let seg = p2a_layout::Segment::new(w[0], w[1]);
        assert!(
            !seg.orthogonal_intersects_rect_interior(ann_rect),
            "auto edge intersected annotation {ann_rect:?} along {seg:?}"
        );
    }
    assert_eq!(res.quality.edge_label_annotation_overlaps, 0);
    assert_eq!(res.quality.missing_visible_edge_labels, 0);
    // Page bounds must contain all label chips, annotations, and waypoints.
    assert!(res.bounds.contains_rect(ann_rect));
    for e in res.edges.values() {
        if let Some(lr) = e.label_rect {
            assert!(res.bounds.contains_rect(lr));
        }
        for &pt in &e.points {
            assert!(res.bounds.contains_point_inclusive(pt));
        }
    }
    Ok(())
}

#[test]
fn stress_5000_edges_respects_1m_check_cap_and_cancellation_aborts_cleanly() -> TestResult {
    let mut nodes = Vec::with_capacity(120);
    for i in 0..120 {
        nodes.push(make_node(&format!("n{i:03}"), &format!("Node {i}"), None));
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
            Some(&format!("Call {e}")),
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
        "stress_5000",
        FlowDirection::Lr,
        vec![],
        nodes,
        edges,
        vec![],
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

    // Cancellation mid-search aborts cleanly with Cancelled.
    let counter = AtomicUsize::new(0);
    let cancel_after_15 = || counter.fetch_add(1, Ordering::Relaxed) >= 15;
    let cancelled = layout_page(&doc, "p1", &opts, &ApproxTextMeasurer, &cancel_after_15);
    assert!(matches!(cancelled, Err(LayoutError::Cancelled)));
    Ok(())
}

#[test]
fn infeasible_manual_pins_emit_diagnostic_without_deleting_overrides() -> TestResult {
    let mut ov = LayoutOverrides::default();
    ov.nodes.insert(
        "a".to_string(),
        NodeLayoutOverride {
            x: Some(40.0),
            y: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov.nodes.insert(
        "blocker".to_string(),
        NodeLayoutOverride {
            x: Some(104.0), // Pressed flush against a.Right!
            y: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov.nodes.insert(
        "b".to_string(),
        NodeLayoutOverride {
            x: Some(320.0),
            y: Some(80.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov.edges.insert(
        "e1".to_string(),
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
    ov.edges.insert(
        "e2".to_string(),
        EdgeLayoutOverride {
            source_port: Some(PortAnchor {
                side: PortSide::Right,
                offset: 0.5,
            }),
            ..Default::default()
        },
    );

    let doc = wrap_doc(
        "infeasible_pin",
        FlowDirection::Lr,
        vec![],
        vec![
            make_node("a", "A", None),
            make_node("blocker", "Blocker", None),
            make_node("b", "B", None),
        ],
        vec![
            make_edge("e1", "a", "b", Some("Blocked")),
            make_edge("e2", "a", "b", Some("Colliding")),
        ],
        vec![],
        ov,
    );
    let doc_before = doc.clone();
    let res = layout_page(
        &doc,
        "p1",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    assert_eq!(doc, doc_before);
    assert_eq!(res.edges["e1"].source_side, PortSide::Right);
    assert_eq!(res.edges["e1"].target_side, PortSide::Left);
    assert!(res
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_INFEASIBLE_MANUAL_PIN));
    Ok(())
}

#[test]
fn smart_ports_prevent_orchestrator_github_detour_and_support_all_4_directions() -> TestResult {
    for dir in [
        FlowDirection::Lr,
        FlowDirection::Rl,
        FlowDirection::Tb,
        FlowDirection::Bt,
    ] {
        let mut ov = LayoutOverrides::default();
        // Orchestrator sits inside Region container; GitHub sits outside above/beside it.
        ov.containers.insert(
            "region".to_string(),
            ContainerLayoutOverride {
                direction: Some(FlowDirection::Tb),
                ..Default::default()
            },
        );
        ov.nodes.insert(
            "orchestrator".to_string(),
            NodeLayoutOverride {
                x: Some(240.0),
                y: Some(220.0),
                pinned: true,
                ..Default::default()
            },
        );
        ov.nodes.insert(
            "github".to_string(),
            NodeLayoutOverride {
                x: Some(120.0),
                y: Some(176.0),
                pinned: true,
                ..Default::default()
            },
        );

        let doc = wrap_doc(
            "orch_gh",
            dir,
            vec![Container {
                id: "region".to_string(),
                kind: ContainerKind::Region,
                label: "us-east-1".to_string(),
                subtitle: None,
                parent: None,
                icon_ref: None,
                border_style: None,
                metadata: BTreeMap::new(),
                iac: None,
                aws_ref: None,
            }],
            vec![
                make_node("orchestrator", "Orchestrator", Some("region")),
                make_node("alarm", "Alarm", Some("region")),
                make_node("github", "GitHub", None),
            ],
            vec![
                make_edge("e_trig", "alarm", "orchestrator", Some("Trigger")),
                make_edge("e_pr", "orchestrator", "github", Some("Open PR")),
            ],
            vec![],
            ov,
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
            "hard error on {dir:?}: {:?}",
            res.quality.hard
        );
        assert_eq!(res.quality.missing_visible_edge_labels, 0);

        let pr = &res.edges["e_pr"];
        let bends = pr.points.len().saturating_sub(2);
        let len: i64 = pr
            .points
            .windows(2)
            .map(|w| w[0].manhattan_distance(w[1]))
            .sum();
        let manhattan = pr.points[0].manhattan_distance(*pr.points.last().ok_or("empty route")?);
        assert!(
            bends <= 3 && len <= manhattan + 64,
            "absurd detour on {dir:?} for Orchestrator -> GitHub: bends={bends}, len={len}, manhattan={manhattan}, route={:?}",
            pr.points
        );
    }
    Ok(())
}

#[test]
fn adaptive_spacing_icon_vs_card_metrics_validation_and_clamp_after_snap() -> TestResult {
    // 1. Validate LayoutMetrics bounds & ordering.
    let bad_neg = LayoutOptions {
        metrics_override: Some(LayoutMetrics {
            node_spacing: -4,
            ..LayoutMetrics::icon_defaults()
        }),
        ..LayoutOptions::default()
    };
    assert!(bad_neg.validate().is_err());

    let bad_gap = LayoutOptions {
        metrics_override: Some(LayoutMetrics {
            layer_gap_base: 100,
            layer_gap_max: 80,
            ..LayoutMetrics::icon_defaults()
        }),
        ..LayoutOptions::default()
    };
    assert!(bad_gap.validate().is_err());

    // 2. Clamp after grid quantization (`max = 300` with `grid = 8` must NOT become `304`).
    let clamp_opts = LayoutOptions {
        grid: 8,
        metrics_override: Some(LayoutMetrics {
            layer_gap_base: 72,
            layer_gap_max: 300,
            ..LayoutMetrics::icon_defaults()
        }),
        ..LayoutOptions::default()
    };
    let doc_wide = wrap_doc(
        "clamp_snap",
        FlowDirection::Lr,
        vec![],
        vec![
            make_node("hub", "Orchestrator", None),
            make_node("t1", "Target 1", None),
            make_node("t2", "Target 2", None),
            make_node("t3", "Target 3", None),
            make_node("t4", "Target 4", None),
        ],
        vec![
            make_edge(
                "e1",
                "hub",
                "t1",
                Some("GetParameter SecureString Decryption True"),
            ),
            make_edge(
                "e2",
                "hub",
                "t2",
                Some("FilterLogEvents CloudWatch Logs Query"),
            ),
            make_edge(
                "e3",
                "hub",
                "t3",
                Some("Invoke Bedrock Converse API Strict Schema"),
            ),
            make_edge(
                "e4",
                "hub",
                "t4",
                Some("Create Pull Request Allowlist Validation"),
            ),
        ],
        vec![],
        LayoutOverrides::default(),
    );
    let res_clamp = layout_page(&doc_wide, "p1", &clamp_opts, &ApproxTextMeasurer, &|| false)?;
    let hub_r = res_clamp.nodes["hub"].body_rect.right();
    let min_target_x = ["t1", "t2", "t3", "t4"]
        .iter()
        .map(|id| res_clamp.nodes[*id].total_bounds().x)
        .min()
        .ok_or("missing targets")?;
    assert!(
        min_target_x - hub_r <= 300,
        "layer gap {} exceeded layer_gap_max=300",
        min_target_x - hub_r
    );

    // 3. Both `icon_defaults` and `card_defaults` across LR & TB keep 0 hard overlaps & 0 missing labels.
    for mode in [NodeDisplayMode::Icon, NodeDisplayMode::Card] {
        for dir in [FlowDirection::Lr, FlowDirection::Tb] {
            let mut d = doc_wide.clone();
            d.pages[0].direction = dir;
            d.pages[0].layout_overrides.theme = Some(LayoutTheme {
                preset: ThemePreset::AwsOfficial,
                edge_routing: EdgeRoutingStyle::Orthogonal,
                node_display: mode,
            });
            let r = layout_page(
                &d,
                "p1",
                &LayoutOptions::default(),
                &ApproxTextMeasurer,
                &|| false,
            )?;
            assert!(
                r.quality.hard.is_clean(),
                "mode={mode:?} dir={dir:?}: {:?}",
                r.quality.hard
            );
            assert_eq!(r.quality.missing_visible_edge_labels, 0);
            assert_eq!(r.quality.edge_label_body_overlaps, 0);
            assert_eq!(r.quality.edge_label_header_overlaps, 0);
        }
    }

    // 4. Backward-compatible deserialization of old `{hard, soft}` LayoutQualityMetrics JSON.
    let legacy_json = r#"{"hard":{"node_overlaps":0,"containment_violations":0,"sibling_container_overlaps":0,"edge_node_intersections":0,"non_orthogonal_segments":0,"collinear_edge_overlaps":0,"non_finite_or_overflow":0},"soft":{"edge_crossings":1,"total_bends":2,"total_edge_length":100,"bounds_area":500,"aspect_ratio_permille":1600,"label_overlaps":0,"fallback_routes":0,"unresolved_overlaps":0}}"#;
    let parsed: LayoutQualityMetrics = serde_json::from_str(legacy_json)?;
    assert_eq!(parsed.edge_label_body_overlaps, 0);
    assert_eq!(parsed.label_search_checks, 0);
    assert!(!parsed.label_search_budget_exhausted);

    // 5. Determinism across YAML parse & repeated runs.
    let yaml_doc = parse_yaml(include_str!(
        "../../../fixtures/schema/logical-architecture.p2a.yaml"
    ))?;
    let a = layout_page(
        &yaml_doc,
        "page_logical",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    let b = layout_page(
        &yaml_doc,
        "page_logical",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    assert_eq!(serde_json::to_string(&a)?, serde_json::to_string(&b)?);
    Ok(())
}

#[test]
fn serverless_all_directions_and_modes_have_zero_port_or_label_collisions() -> TestResult {
    let base_doc = parse_yaml(include_str!(
        "../../../fixtures/schema/serverless_incident_remediation.p2a.yaml"
    ))?;
    let measurer = ApproxTextMeasurer;
    let opts = LayoutOptions::default();

    for mode in [NodeDisplayMode::Icon, NodeDisplayMode::Card] {
        for dir in [
            FlowDirection::Lr,
            FlowDirection::Rl,
            FlowDirection::Tb,
            FlowDirection::Bt,
        ] {
            let mut doc = base_doc.clone();
            doc.pages[0].direction = dir;
            doc.pages[0].layout_overrides.theme = Some(LayoutTheme {
                preset: ThemePreset::AwsOfficial,
                edge_routing: EdgeRoutingStyle::Orthogonal,
                node_display: mode,
            });
            let res = layout_page(&doc, "page_main", &opts, &measurer, &|| false)?;
            let ctx = format!("serverless mode={mode:?} dir={dir:?}");
            assert!(res.quality.hard.is_clean(), "{ctx}: {:?}", res.quality.hard);
            assert_eq!(res.quality.edge_label_body_overlaps, 0, "{ctx}");
            assert_eq!(res.quality.edge_label_header_overlaps, 0, "{ctx}");
            assert_eq!(res.quality.edge_label_annotation_overlaps, 0, "{ctx}");
            assert_eq!(res.quality.edge_label_label_overlaps, 0, "{ctx}");
            assert_eq!(res.quality.soft.label_overlaps, 0, "{ctx}");
            assert_eq!(res.quality.missing_visible_edge_labels, 0, "{ctx}");
            assert!(!res.quality.label_search_budget_exhausted, "{ctx}");
        }
    }
    Ok(())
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

fn make_wall(id: &str, text: &str) -> Annotation {
    Annotation {
        id: id.to_string(),
        kind: AnnotationKind::Callout,
        text: text.to_string(),
        parent: None,
        attach_to: None,
    }
}

#[test]
fn unrelated_container_blocked_corridors_and_no_path_preserve_deterministic_fallback() -> TestResult
{
    let measurer = ApproxTextMeasurer;

    // 1. Sealed outer walls block top/bottom corridors around `mid`, forcing backward edge to
    //    fall back gracefully through `mid`'s open interior lane despite strong soft penalties.
    let mut ov_open_mid = LayoutOverrides::default();
    ov_open_mid.containers.insert(
        "mid".to_string(),
        ContainerLayoutOverride {
            x: Some(200.0),
            y: Some(144.0),
            w: Some(200.0),
            h: Some(200.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_open_mid.nodes.insert(
        "dst".to_string(),
        NodeLayoutOverride {
            x: Some(80.0),
            y: Some(224.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_open_mid.nodes.insert(
        "mid_svc".to_string(),
        NodeLayoutOverride {
            x: Some(264.0),
            y: Some(192.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_open_mid.nodes.insert(
        "src".to_string(),
        NodeLayoutOverride {
            x: Some(456.0),
            y: Some(224.0),
            pinned: true,
            ..Default::default()
        },
    );
    ov_open_mid.edges.insert(
        "e_back".to_string(),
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
    let wall_specs = [
        ("wall_top", 40.0, 64.0, 520.0, 96.0),
        ("wall_bot", 40.0, 328.0, 520.0, 96.0),
        ("wall_left", 40.0, 128.0, 32.0, 232.0),
        ("wall_right", 528.0, 128.0, 32.0, 232.0),
    ];
    let mut annotations = Vec::new();
    for (id, x, y, w, h) in wall_specs {
        annotations.push(make_wall(id, id));
        ov_open_mid.annotations.insert(
            id.to_string(),
            AnnotationLayoutOverride {
                x: Some(x),
                y: Some(y),
                w: Some(w),
                h: Some(h),
                pinned: true,
                ..Default::default()
            },
        );
    }

    let doc_open_mid = wrap_doc(
        "blocked_corridor_fallback",
        FlowDirection::Lr,
        vec![make_container(
            "mid",
            ContainerKind::ComponentGroup,
            "Middle",
            None,
        )],
        vec![
            make_node("dst", "Destination", None),
            make_node("mid_svc", "Middle Service", Some("mid")),
            make_node("src", "Caller", None),
        ],
        vec![make_edge("e_back", "src", "dst", Some("Reverse Call"))],
        annotations.clone(),
        ov_open_mid.clone(),
    );
    let res_open_mid = layout_page(
        &doc_open_mid,
        "p1",
        &LayoutOptions::default(),
        &measurer,
        &|| false,
    )?;
    assert_eq!(res_open_mid.quality.hard.edge_node_intersections, 0);
    assert_eq!(res_open_mid.quality.hard.non_orthogonal_segments, 0);
    assert!(res_open_mid.edges["e_back"].points.len() >= 2);
    assert!(res_open_mid.edges["e_back"].label_rect.is_some());

    // 2. When the interior corridor is also completely blocked (no A* path exists under soft
    //    penalties or relaxed retry), router falls back deterministically without panic/empty path.
    let mut ov_no_path = ov_open_mid;
    annotations.push(make_wall("wall_mid", "wall_mid"));
    ov_no_path.annotations.insert(
        "wall_mid".to_string(),
        AnnotationLayoutOverride {
            x: Some(192.0),
            y: Some(128.0),
            w: Some(216.0),
            h: Some(232.0),
            pinned: true,
            ..Default::default()
        },
    );
    let doc_no_path = wrap_doc(
        "no_path_fallback",
        FlowDirection::Lr,
        vec![make_container(
            "mid",
            ContainerKind::ComponentGroup,
            "Middle",
            None,
        )],
        vec![
            make_node("dst", "Destination", None),
            make_node("mid_svc", "Middle Service", Some("mid")),
            make_node("src", "Caller", None),
        ],
        vec![make_edge("e_back", "src", "dst", Some("Reverse Call"))],
        annotations,
        ov_no_path,
    );
    let res_a = layout_page(
        &doc_no_path,
        "p1",
        &LayoutOptions::default(),
        &measurer,
        &|| false,
    )?;
    let res_b = layout_page(
        &doc_no_path,
        "p1",
        &LayoutOptions::default(),
        &measurer,
        &|| false,
    )?;
    assert_eq!(
        serde_json::to_string(&res_a)?,
        serde_json::to_string(&res_b)?
    );
    let route = &res_a.edges["e_back"];
    assert_eq!(route.origin, RouteOrigin::FallbackOrthogonal);
    assert!(route.points.len() >= 2);
    assert_eq!(res_a.quality.hard.non_orthogonal_segments, 0);
    assert!(route.label_rect.is_some());
    assert!(res_a
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_ROUTE_FALLBACK));
    Ok(())
}

fn make_container_with_sub(
    id: &str,
    kind: ContainerKind,
    label: &str,
    subtitle: Option<&str>,
    parent: Option<&str>,
) -> Container {
    let mut c = make_container(id, kind, label, parent);
    c.subtitle = subtitle.map(str::to_string);
    c
}

#[test]
fn u5_container_header_min_w_expands_for_label_subtitle_badge_and_clamps_at_576() -> TestResult {
    let measurer = ApproxTextMeasurer;
    let metrics = LayoutMetrics::icon_defaults();
    let opts = LayoutOptions::default();

    // 1. Concrete ExternalZone case: "GitHub & Review" + "Human review control" + badge "EXTERNAL ZONE"
    let ext_doc = wrap_doc(
        "u5_github_review",
        FlowDirection::Lr,
        vec![make_container_with_sub(
            "ext_review",
            ContainerKind::ExternalZone,
            "GitHub & Review",
            Some("Human review control"),
            None,
        )],
        vec![Node {
            kind: NodeKind::ExternalSystem,
            ..make_node("gh", "GitHub", Some("ext_review"))
        }],
        vec![],
        vec![],
        LayoutOverrides::default(),
    );
    let ext_res = layout_page(&ext_doc, "p1", &opts, &measurer, &|| false)?;
    assert!(ext_res.quality.hard.is_clean());
    let ext_cg = &ext_res.containers["ext_review"];
    let label_w = measurer.measure_line_width("GitHub & Review", metrics.label_font_size);
    let subtitle_w =
        measurer.measure_line_width(" (Human review control)", metrics.subtitle_font_size) + 6;
    let badge_w = measurer.measure_line_width("EXTERNAL ZONE", metrics.subtitle_font_size) + 28;
    let icon_allowance = 20;
    let expected_title_w = label_w + subtitle_w;
    assert!(
        ext_cg.outer_rect.w >= icon_allowance + label_w + subtitle_w + badge_w + 24,
        "ExternalZone outer_rect.w ({}) must cover icon + label + subtitle + badge + padding",
        ext_cg.outer_rect.w
    );
    assert_eq!(ext_cg.title_rect.w, expected_title_w);
    assert!(
        ext_cg.title_rect.x + expected_title_w <= ext_cg.outer_rect.right(),
        "title_rect + subtitle overflowed outer_rect.right(): {:?} vs {:?}",
        ext_cg.title_rect,
        ext_cg.outer_rect
    );

    // 2. Mandatory boundary test for MAX_HEADER_MIN_W = 576 (proves 480 cap would clip valid §1.3 labels):
    //    exact 32-char label + exact 24-char subtitle on ExternalZone and Custom("external_system").
    let sub_24 = "Manual approval required";
    assert_eq!(sub_24.chars().count(), 24);
    for (case_name, kind, label_32) in [
        (
            "external_zone_32_24",
            ContainerKind::ExternalZone,
            "External Partner Integration Hub",
        ),
        (
            "custom_external_system_32_24",
            ContainerKind::Custom("external_system".to_string()),
            "AWS External Gateway Environment",
        ),
    ] {
        assert_eq!(label_32.chars().count(), 32, "{case_name}");
        let boundary_doc = wrap_doc(
            case_name,
            FlowDirection::Lr,
            vec![make_container_with_sub(
                "bound_box",
                kind,
                label_32,
                Some(sub_24),
                None,
            )],
            vec![],
            vec![],
            vec![],
            LayoutOverrides::default(),
        );
        let boundary_res = layout_page(&boundary_doc, "p1", &opts, &measurer, &|| false)?;
        let cg = &boundary_res.containers["bound_box"];
        let lw = measurer.measure_line_width(label_32, metrics.label_font_size);
        let sw =
            measurer.measure_line_width(&format!(" ({sub_24})"), metrics.subtitle_font_size) + 6;
        let tw = lw + sw;
        assert!(
            cg.outer_rect.w > 480 && cg.outer_rect.w <= 576,
            "{case_name}: outer_rect.w={} must be in (480, 576]",
            cg.outer_rect.w
        );
        assert_eq!(cg.title_rect.w, tw, "{case_name}");
        assert!(
            cg.title_rect.x + tw <= cg.outer_rect.right(),
            "{case_name}: title_rect.x + title_w exceeded outer_rect.right()"
        );
    }

    // 3. Super-long label (> 100 chars) clamps cleanly at MAX_HEADER_MIN_W = 576.
    let super_long = "ExternalPartnerIntegrationGatewayWithVeryLongEnterpriseGovernanceNameThatExceedsOneHundredCharactersSafely";
    assert!(super_long.chars().count() > 100);
    let long_doc = wrap_doc(
        "u5_super_long",
        FlowDirection::Lr,
        vec![make_container_with_sub(
            "long_ext",
            ContainerKind::ExternalZone,
            super_long,
            Some(sub_24),
            None,
        )],
        vec![],
        vec![],
        vec![],
        LayoutOverrides::default(),
    );
    let long_res = layout_page(&long_doc, "p1", &opts, &measurer, &|| false)?;
    assert!(long_res.quality.hard.is_clean());
    assert!(
        long_res.containers["long_ext"].outer_rect.w <= 576,
        "super-long container header must clamp at 576, got {}",
        long_res.containers["long_ext"].outer_rect.w
    );

    // 4. ComponentGroup (`minimalHeader`) reserves zero badge & zero fallback icon width.
    let min_label = "Core Commerce Processing Services";
    let min_label_w = measurer.measure_line_width(min_label, metrics.label_font_size);
    let min_doc = wrap_doc(
        "u5_minimal_header",
        FlowDirection::Lr,
        vec![
            make_container_with_sub(
                "grp_box",
                ContainerKind::ComponentGroup,
                min_label,
                None,
                None,
            ),
            make_container_with_sub(
                "ext_box",
                ContainerKind::ExternalZone,
                min_label,
                None,
                None,
            ),
        ],
        vec![],
        vec![],
        vec![],
        LayoutOverrides::default(),
    );
    let min_res = layout_page(&min_doc, "p1", &opts, &measurer, &|| false)?;
    let expected_grp_label_w = (min_label_w * 124 + 99) / 100;
    assert_eq!(
        min_res.containers["grp_box"].outer_rect.w,
        snap_up_to_grid(
            (expected_grp_label_w + 28).max(metrics.container_min_w),
            opts.grid
        )
    );
    assert!(
        min_res.containers["ext_box"].outer_rect.w > min_res.containers["grp_box"].outer_rect.w
    );

    // 5. Top container port avoids inline subtitle via updated SceneContainer.title_w.
    let mut port_ov = LayoutOverrides::default();
    port_ov.containers.insert(
        "ext_port".to_string(),
        ContainerLayoutOverride {
            x: Some(40.0),
            y: Some(160.0),
            pinned: true,
            ..Default::default()
        },
    );
    port_ov.nodes.insert(
        "caller".to_string(),
        NodeLayoutOverride {
            x: Some(280.0),
            y: Some(40.0),
            pinned: true,
            ..Default::default()
        },
    );
    port_ov.edges.insert(
        "e_top".to_string(),
        EdgeLayoutOverride {
            target_port: Some(PortAnchor {
                side: PortSide::Top,
                offset: 0.5,
            }),
            ..Default::default()
        },
    );
    let port_doc = wrap_doc(
        "u5_top_port_subtitle",
        FlowDirection::Lr,
        vec![make_container_with_sub(
            "ext_port",
            ContainerKind::ExternalZone,
            "GitHub & Review",
            Some("Human review control"),
            None,
        )],
        vec![make_node("caller", "Caller", None)],
        vec![make_edge("e_top", "caller", "ext_port", Some("Review"))],
        vec![],
        port_ov,
    );
    let port_res = layout_page(&port_doc, "p1", &opts, &measurer, &|| false)?;
    let port_cg = &port_res.containers["ext_port"];
    let top_port = port_cg
        .ports
        .iter()
        .find(|p| p.edge_id == "e_top" && p.side == PortSide::Top)
        .ok_or("missing top port on ext_port")?;
    assert!(
        top_port.point.x >= port_cg.title_rect.right() + 12,
        "top container port ({:?}) overlapped inline subtitle title_rect ({:?})",
        top_port.point,
        port_cg.title_rect
    );
    Ok(())
}
