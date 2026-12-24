use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use p2a_layout::codes;
use p2a_layout::geometry::{
    simplify_orthogonal_polyline, snap_to_grid, snap_up_to_grid, IntPoint, IntRect, Segment,
};
use p2a_layout::{
    layout_document, layout_page, wrap_text, ApproxTextMeasurer, LayoutError, LayoutLimits,
    LayoutOptions, RouteOrigin, TextMeasurer,
};
use p2a_schema::layout::{EdgeRoutingStyle, LayoutTheme, NodeDisplayMode, ThemePreset};
use p2a_schema::{parse_yaml, FlowDirection};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn integer_geometry_operations_and_checked_bounds() -> TestResult {
    let a = IntRect::new_checked(0, 0, 64, 64, 1_000_000)?;
    let b = IntRect::new_checked(64, 0, 64, 64, 1_000_000)?;
    // Touching edges do NOT count as strict overlap.
    assert!(!a.intersects_strict(b));
    assert!(a.intersects_inclusive(b));

    let c = IntRect::new_checked(32, 32, 64, 64, 1_000_000)?;
    assert!(a.intersects_strict(c));
    let u = a.union_checked(c, 1_000_000)?;
    assert_eq!(u, IntRect::new(0, 0, 96, 96));
    assert!(u.contains_rect(a));
    assert!(u.contains_rect(c));

    // Checked bound rejects coordinates beyond coord_bound.
    let overflow = IntRect::new_checked(999_990, 0, 50, 50, 1_000_000);
    assert!(matches!(overflow, Err(LayoutError::LimitExceeded { .. })));

    // Segment checks.
    let h = Segment::new(IntPoint::new(0, 16), IntPoint::new(100, 16));
    let v = Segment::new(IntPoint::new(50, 0), IntPoint::new(50, 40));
    assert!(h.is_orthogonal() && v.is_orthogonal());
    assert!(h.orthogonal_crosses(v));
    assert!(h.orthogonal_intersects_rect_interior(a));
    assert!(!Segment::new(IntPoint::new(0, 0), IntPoint::new(64, 0))
        .orthogonal_intersects_rect_interior(a));

    let h2 = Segment::new(IntPoint::new(20, 16), IntPoint::new(120, 16));
    assert!(h.collinear_overlaps(h2));

    assert_eq!(snap_to_grid(13, 8), 16);
    assert_eq!(snap_to_grid(11, 8), 8);
    assert_eq!(snap_up_to_grid(17, 8), 24);

    let simplified = simplify_orthogonal_polyline(vec![
        IntPoint::new(0, 0),
        IntPoint::new(10, 0),
        IntPoint::new(20, 0),
        IntPoint::new(20, 0),
        IntPoint::new(20, 30),
    ]);
    assert_eq!(
        simplified,
        vec![
            IntPoint::new(0, 0),
            IntPoint::new(20, 0),
            IntPoint::new(20, 30)
        ]
    );
    Ok(())
}

#[test]
fn text_measurer_handles_ascii_cjk_and_widens_long_labels_without_truncation() {
    let measurer = ApproxTextMeasurer;
    assert_eq!(measurer.measure_line_width("漢", 12), 12);
    assert!(measurer.measure_line_width("MW", 12) > measurer.measure_line_width("ii", 12));

    let long_label = "Amazon Elastic Kubernetes Service Managed Node Group For High Throughput Analytics Workloads Across Multiple Availability Zones";
    let wrapped = wrap_text(long_label, 80, 12, 16, 4, &measurer);
    assert!(
        wrapped.widened,
        "very long label must widen instead of truncating"
    );
    assert!(wrapped.lines.len() <= 4);
    let rejoined = wrapped.lines.join(" ");
    assert_eq!(
        rejoined, long_label,
        "no characters may be lost during wrapping"
    );
}

#[test]
fn precondition_limits_and_cancellation_return_typed_errors() -> TestResult {
    let measurer = ApproxTextMeasurer;

    // 1) Container cycle fails P0 precondition with InvalidTopology.
    let cycle_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "cycle_test", title: "Cycle" }
pages:
  - id: "p1"
    name: "P1"
    topology:
      containers:
        - { id: "c1", kind: "component_group", label: "C1", parent: "c2" }
        - { id: "c2", kind: "component_group", label: "C2", parent: "c1" }
      nodes: []
      edges: []
"#,
    )?;
    let Err(err) = layout_page(
        &cycle_doc,
        "p1",
        &LayoutOptions::default(),
        &measurer,
        &|| false,
    ) else {
        return Err("container cycle must fail precondition".into());
    };
    assert_eq!(err.error_code(), "LAYOUT_INVALID_TOPOLOGY");
    assert!(!err.is_retryable());

    // 2) Missing page ID returns PageNotFound.
    let valid_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "simple", title: "Simple" }
pages:
  - id: "p1"
    name: "P1"
    topology:
      nodes:
        - { id: "n1", label: "N1" }
"#,
    )?;
    let Err(err) = layout_page(
        &valid_doc,
        "missing",
        &LayoutOptions::default(),
        &measurer,
        &|| false,
    ) else {
        return Err("missing page must fail".into());
    };
    assert_eq!(err.error_code(), "LAYOUT_PAGE_NOT_FOUND");

    // 3) Invalid grid option returns InvalidOptions.
    let bad_opts = LayoutOptions {
        grid: 0,
        ..LayoutOptions::default()
    };
    let Err(err) = layout_page(&valid_doc, "p1", &bad_opts, &measurer, &|| false) else {
        return Err("grid=0 must fail".into());
    };
    assert_eq!(err.error_code(), "LAYOUT_INVALID_OPTIONS");

    // 4) Node limit exceeded returns LimitExceeded.
    let tight_opts = LayoutOptions {
        limits: LayoutLimits {
            max_nodes: 0,
            ..LayoutLimits::default()
        },
        ..LayoutOptions::default()
    };
    let Err(err) = layout_page(&valid_doc, "p1", &tight_opts, &measurer, &|| false) else {
        return Err("max_nodes=0 must fail".into());
    };
    assert_eq!(err.error_code(), "LAYOUT_LIMIT_EXCEEDED");

    // 5) Cancellation callback returns retryable Cancelled.
    let calls = AtomicUsize::new(0);
    let cancel_cb = || calls.fetch_add(1, Ordering::Relaxed) >= 1;
    let Err(err) = layout_page(
        &valid_doc,
        "p1",
        &LayoutOptions::default(),
        &measurer,
        &cancel_cb,
    ) else {
        return Err("cancellation must abort layout".into());
    };
    assert_eq!(err.error_code(), "LAYOUT_CANCELLED");
    assert!(err.is_retryable());

    Ok(())
}

#[test]
fn supports_all_four_flow_directions_card_mode_and_routing_styles() -> TestResult {
    let measurer = ApproxTextMeasurer;
    let base_yaml = r#"
schema_version: 1
meta: { id: "dir_modes", title: "Directions" }
pages:
  - id: "page_main"
    name: "Main"
    direction: "LR"
    topology:
      nodes:
        - { id: "a", label: "Alpha" }
        - { id: "b", label: "Beta" }
      edges:
        - { id: "e1", from: "a", to: "b", label: "calls" }
"#;

    for dir in [
        FlowDirection::Lr,
        FlowDirection::Tb,
        FlowDirection::Rl,
        FlowDirection::Bt,
    ] {
        let mut doc = parse_yaml(base_yaml)?;
        doc.pages[0].direction = dir;
        let res = layout_page(
            &doc,
            "page_main",
            &LayoutOptions::default(),
            &measurer,
            &|| false,
        )?;
        assert!(
            res.quality.hard.is_clean(),
            "hard violations on {dir:?}: {:?}",
            res.quality.hard
        );
        let a = res.nodes["a"].body_rect.center();
        let b = res.nodes["b"].body_rect.center();
        match dir {
            FlowDirection::Lr => assert!(a.x < b.x, "LR must place a left of b"),
            FlowDirection::Rl => assert!(a.x > b.x, "RL must place a right of b"),
            FlowDirection::Tb => assert!(a.y < b.y, "TB must place a above b"),
            FlowDirection::Bt => assert!(a.y > b.y, "BT must place a below b"),
        }
    }

    // Card mode + Straight routing
    let mut card_doc = parse_yaml(base_yaml)?;
    card_doc.pages[0].layout_overrides.theme = Some(LayoutTheme {
        preset: ThemePreset::AwsOfficial,
        edge_routing: EdgeRoutingStyle::Straight,
        node_display: NodeDisplayMode::Card,
    });
    let card_res = layout_document(&card_doc, &LayoutOptions::default(), &measurer, &|| false)?;
    assert_eq!(card_res[0].edges["e1"].origin, RouteOrigin::AutoStraight);
    assert!(card_res[0].nodes["a"].body_rect.w >= 168);

    // Bezier falls back to orthogonal with explicit diagnostic
    let mut bezier_doc = parse_yaml(base_yaml)?;
    bezier_doc.pages[0].layout_overrides.theme = Some(LayoutTheme {
        preset: ThemePreset::AwsOfficial,
        edge_routing: EdgeRoutingStyle::Bezier,
        node_display: NodeDisplayMode::Icon,
    });
    let bezier_res = layout_page(
        &bezier_doc,
        "page_main",
        &LayoutOptions::default(),
        &measurer,
        &|| false,
    )?;
    assert!(bezier_res
        .diagnostics
        .iter()
        .any(|d| d.code == codes::LAYOUT_ROUTING_STYLE_FALLBACK));
    assert!(bezier_res.quality.hard.is_clean());
    Ok(())
}

#[test]
fn invariant_l4_forbids_floating_point_outside_overrides_module() -> TestResult {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in fs::read_dir(&src_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if file_name == "overrides.rs" {
            continue;
        }
        let content = fs::read_to_string(&path)?;
        for (line_no, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            assert!(
                !contains_token(trimmed, "f64") && !contains_token(trimmed, "f32"),
                "L4 violation: floating-point token found in {}:{} -> {}",
                file_name,
                line_no + 1,
                trimmed
            );
        }
    }
    Ok(())
}

fn contains_token(line: &str, token: &str) -> bool {
    line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|part| part == token)
}
