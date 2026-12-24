//! Regression tests for opposite-face port alignment and clean perpendicular edge stubs.
//!
//! Guards against crooked micro-hooks (4px-12px Z-jogs slammed against node borders) such as
//! `lambda_api -> dynamodb` in `aws_serverless_api`, 1-line vs 2-line label height mismatches,
//! and ensures pinned ports/waypoints remain untouched.

use p2a_layout::{
    layout_page, ApproxTextMeasurer, EdgeRoute, IntPoint, IntRect, LayoutOptions, Segment,
};
use p2a_schema::layout::{
    EdgeLayoutOverride, LabelPosition, LayoutOverrides, Point2D, PortAnchor, PortSide,
};
use p2a_schema::{parse_yaml, FlowDirection};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn seg_len(a: IntPoint, b: IntPoint) -> i32 {
    (a.x - b.x).abs().saturating_add((a.y - b.y).abs())
}

fn assert_edges_attached_and_clean_stubs(
    res: &p2a_layout::LayoutResult,
    label: &str,
) -> TestResult {
    assert!(
        res.quality.hard.is_clean(),
        "{label}: hard violations: {:?}",
        res.quality.hard
    );
    assert_eq!(
        res.quality.edge_label_body_overlaps, 0,
        "{label}: body overlaps"
    );
    assert_eq!(
        res.quality.edge_label_header_overlaps, 0,
        "{label}: header overlaps"
    );
    assert_eq!(
        res.quality.edge_label_annotation_overlaps, 0,
        "{label}: annotation overlaps"
    );
    assert_eq!(
        res.quality.edge_label_label_overlaps, 0,
        "{label}: label overlaps"
    );
    assert_eq!(
        res.quality.edge_label_foreign_wire_overlaps, 0,
        "{label}: foreign wire overlaps"
    );

    for (eid, edge) in &res.edges {
        let pts = &edge.points;
        assert!(pts.len() >= 2, "{label}: edge '{eid}' has < 2 points");
        let src_node = res.nodes.get(&edge.effective_from);
        let dst_node = res.nodes.get(&edge.effective_to);
        let src_rect = src_node
            .map(|n| n.body_rect)
            .or_else(|| {
                res.containers
                    .get(&edge.effective_from)
                    .map(|c| c.outer_rect)
            })
            .ok_or_else(|| format!("{label}: missing source entity '{}'", edge.effective_from))?;
        let dst_rect = dst_node
            .map(|n| n.body_rect)
            .or_else(|| res.containers.get(&edge.effective_to).map(|c| c.outer_rect))
            .ok_or_else(|| format!("{label}: missing target entity '{}'", edge.effective_to))?;
        let src_ok = if let Some(n) = src_node {
            on_node_face(pts[0], edge.source_side, n)
        } else {
            on_rect_border(pts[0], src_rect)
        };
        let dst_ok = if let Some(n) = dst_node {
            on_node_face(pts[pts.len() - 1], edge.target_side, n)
        } else {
            on_rect_border(pts[pts.len() - 1], dst_rect)
        };
        assert!(
            src_ok,
            "{label}: edge '{eid}' start {:?} detached from source face {:?} ({:?})",
            pts[0], edge.source_side, src_rect
        );
        assert!(
            dst_ok,
            "{label}: edge '{eid}' end {:?} detached from target face {:?} ({:?})",
            pts[pts.len() - 1],
            edge.target_side,
            dst_rect
        );
        if pts.len() >= 4 {
            let first = seg_len(pts[0], pts[1]);
            let last = seg_len(pts[pts.len() - 2], pts[pts.len() - 1]);
            assert!(
                first >= 24 && last >= 24,
                "{label}: edge '{eid}' has cramped micro-hook stubs (first={first}, last={last}): {pts:?}"
            );
        }
        for seg in pts.windows(2) {
            assert!(
                Segment::new(seg[0], seg[1]).is_orthogonal(),
                "{label}: edge '{eid}' has non-orthogonal segment {seg:?}"
            );
        }
    }
    Ok(())
}

fn on_rect_border(pt: IntPoint, r: IntRect) -> bool {
    let on_x = pt.x == r.x || pt.x == r.right();
    let on_y = pt.y == r.y || pt.y == r.bottom();
    (on_x && pt.y >= r.y && pt.y <= r.bottom()) || (on_y && pt.x >= r.x && pt.x <= r.right())
}

fn on_node_face(pt: IntPoint, side: PortSide, n: &p2a_layout::NodeGeometry) -> bool {
    let br = n.body_rect;
    let lr = n.label_rect;
    let has_label = !lr.is_empty();
    let (fixed, lo, hi) = match side {
        PortSide::Top => {
            let y = if has_label && n.label_position == LabelPosition::Top {
                lr.y
            } else {
                br.y
            };
            (y, br.x, br.right())
        }
        PortSide::Bottom => {
            let y = if has_label && n.label_position == LabelPosition::Bottom {
                lr.bottom()
            } else {
                br.bottom()
            };
            (y, br.x.min(lr.x), br.right().max(lr.right()))
        }
        PortSide::Left => {
            let x = if has_label && n.label_position == LabelPosition::Left {
                lr.x
            } else {
                br.x
            };
            (x, br.y, br.bottom())
        }
        PortSide::Right => {
            let x = if has_label && n.label_position == LabelPosition::Right {
                lr.right()
            } else {
                br.right()
            };
            (x, br.y, br.bottom())
        }
    };
    match side {
        PortSide::Top | PortSide::Bottom => pt.y == fixed && pt.x >= lo - 1 && pt.x <= hi + 1,
        PortSide::Left | PortSide::Right => pt.x == fixed && pt.y >= lo - 1 && pt.y <= hi + 1,
    }
}

#[test]
fn same_row_fanout_stays_straight_without_micro_hook() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "serverless_api_align", title: "AWS Serverless API" }
pages:
  - id: "page_canvas"
    name: "Canvas"
    direction: "LR"
    topology:
      containers:
        - { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }
      nodes:
        - { id: "users", kind: "actor", label: "Users" }
        - { id: "apigw", kind: "service", label: "Amazon API Gateway", parent: "aws_cloud" }
        - { id: "cognito", kind: "service", label: "Amazon Cognito", parent: "aws_cloud" }
        - { id: "lambda_api", kind: "service", label: "AWS Lambda", subtitle: "API Handler", parent: "aws_cloud" }
        - { id: "cloudwatch", kind: "service", label: "Amazon CloudWatch", subtitle: "Logs & Metrics", parent: "aws_cloud" }
        - { id: "dynamodb", kind: "database", label: "Amazon DynamoDB", subtitle: "Application Table", parent: "aws_cloud" }
      edges:
        - { id: "e1", from: "users", to: "apigw", label: "HTTPS" }
        - { id: "e2", from: "apigw", to: "cognito", label: "Auth" }
        - { id: "e3", from: "apigw", to: "lambda_api", label: "Invoke" }
        - { id: "e4", from: "lambda_api", to: "dynamodb", label: "CRUD" }
        - { id: "e5", from: "lambda_api", to: "cloudwatch", label: "Logs" }
"#,
    )?;
    let res = layout_page(
        &doc,
        "page_canvas",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    assert_edges_attached_and_clean_stubs(&res, "serverless_api_align")?;

    let e4 = &res.edges["e4"];
    assert_eq!(
        e4.points.len(),
        2,
        "lambda_api -> dynamodb must be a straight 0-bend arrow, got {:?}",
        e4.points
    );
    assert_eq!(e4.points[0].y, e4.points[1].y);
    assert!(e4.points[0].x < e4.points[1].x);
    Ok(())
}

#[test]
fn unequal_label_height_pair_aligns_straight() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "unequal_label_align", title: "Unequal Label Align" }
pages:
  - id: "page_main"
    name: "Main"
    direction: "LR"
    topology:
      containers:
        - { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }
      nodes:
        - { id: "apigw", kind: "service", label: "Amazon API Gateway", parent: "aws_cloud" }
        - { id: "fn_orders", kind: "service", label: "AWS Lambda", subtitle: "OrdersHandler", parent: "aws_cloud" }
      edges:
        - { id: "e_api_fn", from: "apigw", to: "fn_orders" }
"#,
    )?;
    let res = layout_page(
        &doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    assert_edges_attached_and_clean_stubs(&res, "unequal_label_align")?;

    let edge = &res.edges["e_api_fn"];
    assert_eq!(
        edge.points.len(),
        2,
        "1-line vs 2-line adjacent pair must align into a straight 2-point segment, got {:?}",
        edge.points
    );
    assert_eq!(edge.points[0].y, edge.points[1].y);
    Ok(())
}

#[test]
fn offset_z_routes_have_clean_corridor_stubs_and_preserve_pins() -> TestResult {
    for (dir, dir_str) in [(FlowDirection::Lr, "LR"), (FlowDirection::Tb, "TB")] {
        let doc = parse_yaml(&format!(
            r#"
schema_version: 1
meta: {{ id: "z_route_{dir_str}", title: "Z Route" }}
pages:
  - id: "page_main"
    name: "Main"
    direction: "{dir_str}"
    topology:
      nodes:
        - {{ id: "hub", label: "Hub" }}
        - {{ id: "top_dst", label: "Top Target" }}
        - {{ id: "mid_dst", label: "Mid Target" }}
        - {{ id: "bot_dst", label: "Bottom Target" }}
      edges:
        - {{ id: "e_top", from: "hub", to: "top_dst", label: "Top" }}
        - {{ id: "e_mid", from: "hub", to: "mid_dst", label: "Mid" }}
        - {{ id: "e_bot", from: "hub", to: "bot_dst", label: "Bot" }}
"#
        ))?;
        let res = layout_page(
            &doc,
            "page_main",
            &LayoutOptions::default(),
            &ApproxTextMeasurer,
            &|| false,
        )?;
        assert_edges_attached_and_clean_stubs(&res, &format!("z_route_{dir:?}"))?;
    }

    // Pinned port & pinned waypoints must remain untouched.
    let mut pinned_doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "pinned_route_check", title: "Pinned Route" }
pages:
  - id: "page_main"
    name: "Main"
    direction: "LR"
    topology:
      nodes:
        - { id: "src", label: "Source" }
        - { id: "dst", label: "Destination" }
      edges:
        - { id: "e_pinned_port", from: "src", to: "dst", label: "Pinned Port" }
        - { id: "e_pinned_wp", from: "src", to: "dst", label: "Pinned WP" }
"#,
    )?;
    let mut ov = LayoutOverrides::default();
    ov.edges.insert(
        "e_pinned_port".to_string(),
        EdgeLayoutOverride {
            source_port: Some(PortAnchor {
                side: PortSide::Right,
                offset: 0.85,
            }),
            target_port: Some(PortAnchor {
                side: PortSide::Left,
                offset: 0.15,
            }),
            ..Default::default()
        },
    );
    ov.edges.insert(
        "e_pinned_wp".to_string(),
        EdgeLayoutOverride {
            waypoints: vec![Point2D { x: 180.0, y: 40.0 }],
            ..Default::default()
        },
    );
    pinned_doc.pages[0].layout_overrides = ov;
    let res = layout_page(
        &pinned_doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    assert!(res.quality.hard.is_clean());
    let e_port: &EdgeRoute = &res.edges["e_pinned_port"];
    assert!(e_port.points.len() >= 4);
    // Pinned source offset 0.85 and target offset 0.15 must be preserved (not snapped to 0.5).
    assert_ne!(e_port.points[0].y, e_port.points[e_port.points.len() - 1].y);
    assert_eq!(e_port.source_side, PortSide::Right);
    assert_eq!(e_port.target_side, PortSide::Left);
    let e_wp: &EdgeRoute = &res.edges["e_pinned_wp"];
    assert_eq!(e_wp.origin, p2a_layout::RouteOrigin::PinnedWaypoints);
    assert!(e_wp.points.iter().any(|p| p.y == 40));
    Ok(())
}

#[test]
fn u_route_top_entry_has_generous_vertical_lead_in_stub() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "u_route_orch_logs", title: "Orchestrator Logs U-Route" }
pages:
  - id: "page_main"
    name: "Main"
    direction: "LR"
    topology:
      containers:
        - { id: "region", kind: "region", label: "Primary Region" }
      nodes:
        - { id: "bedrock", kind: "service", label: "Amazon Bedrock", parent: "region" }
        - { id: "demo_lambda", kind: "service", label: "Demo Lambda", parent: "region" }
        - { id: "cw_logs_demo", kind: "service", label: "CloudWatch Logs (Demo)", subtitle: "Invocation logs", parent: "region" }
        - { id: "orchestrator_lambda", kind: "service", label: "Orchestrator Lambda", parent: "region" }
        - { id: "cw_logs_orch", kind: "service", label: "CloudWatch Logs (Orch)", subtitle: "Audit logs", parent: "region" }
        - { id: "orch_dlq", kind: "queue", label: "Orchestrator DLQ", parent: "region" }
        - { id: "ssm_store", kind: "service", label: "SSM Parameter Store", parent: "region" }
      edges:
        - { id: "edge_bedrock_logging", from: "bedrock", to: "cw_logs_demo", label: "Logs" }
        - { id: "edge_demo_logs", from: "demo_lambda", to: "cw_logs_demo", label: "Logs" }
        - { id: "edge_logs_orch", from: "cw_logs_demo", to: "orchestrator_lambda", label: "Read" }
        - { id: "edge_orch_bedrock", from: "orchestrator_lambda", to: "bedrock", label: "Invoke" }
        - { id: "edge_orch_logs", from: "orchestrator_lambda", to: "cw_logs_orch", label: "Audit" }
        - { id: "edge_orch_logs_read", from: "cw_logs_orch", to: "orchestrator_lambda", label: "Read" }
        - { id: "edge_orch_dlq", from: "orchestrator_lambda", to: "orch_dlq", label: "Retry" }
        - { id: "edge_orch_ssm", from: "orchestrator_lambda", to: "ssm_store", label: "Config" }
"#,
    )?;
    let res = layout_page(
        &doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    assert_edges_attached_and_clean_stubs(&res, "u_route_orch_logs")?;

    // Every edge targeting orchestrator_lambda on Left face must enter horizontally from the left,
    // never sliding down the node's own border, with a clean >= 24px straight shaft.
    let orch_body = res.nodes["orchestrator_lambda"].body_rect;
    for (eid, edge) in &res.edges {
        if edge.effective_to == "orchestrator_lambda" && edge.target_side == PortSide::Left {
            let pts = &edge.points;
            let a = pts[pts.len() - 2];
            let b = pts[pts.len() - 1];
            assert!(
                b.x > a.x && b.y == a.y,
                "{eid} must enter orchestrator_lambda horizontally from left, got {a:?} -> {b:?}"
            );
            assert!(
                seg_len(a, b) >= 24,
                "{eid} entry shaft too short ({}px): {:?}",
                seg_len(a, b),
                pts
            );
            for w in pts.windows(2) {
                assert!(
                    !(w[0].x == orch_body.x
                        && w[1].x == orch_body.x
                        && w[0].y.min(w[1].y) < orch_body.bottom()
                        && w[0].y.max(w[1].y) > orch_body.y),
                    "{eid} runs vertically along orchestrator_lambda left border: {pts:?}"
                );
            }
        }
        if edge.effective_to == "cw_logs_orch" && edge.target_side == PortSide::Top {
            let pts = &edge.points;
            let a = pts[pts.len() - 2];
            let b = pts[pts.len() - 1];
            assert!(
                b.y > a.y && b.x == a.x,
                "{eid} must enter cw_logs_orch vertically downward from top, got {a:?} -> {b:?}"
            );
            assert!(
                seg_len(a, b) >= 24,
                "{eid} top entry hook too short ({}px): {:?}",
                seg_len(a, b),
                pts
            );
        }
    }
    Ok(())
}

#[test]
fn nudging_never_destroys_port_entry_direction_or_hugs_node_border() -> TestResult {
    // Hub fanning 4 edges to 4 vertically stacked targets whose left ports share the same X
    // creates strong vertical collinear overlap pressure; nudging must never turn any target entry
    // into a vertical wire hugging the target node's left border.
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "nudging_converge", title: "Nudging Converge" }
pages:
  - id: "page_main"
    name: "Main"
    direction: "LR"
    topology:
      containers:
        - { id: "cloud", kind: "aws_cloud", label: "AWS Cloud" }
      nodes:
        - { id: "hub", kind: "service", label: "Hub Router", parent: "cloud" }
        - { id: "t1", kind: "service", label: "Worker One", parent: "cloud" }
        - { id: "t2", kind: "service", label: "Worker Two", parent: "cloud" }
        - { id: "t3", kind: "service", label: "Worker Three", parent: "cloud" }
        - { id: "t4", kind: "service", label: "Worker Four", parent: "cloud" }
      edges:
        - { id: "e1", from: "hub", to: "t1", label: "a" }
        - { id: "e2", from: "hub", to: "t2", label: "b" }
        - { id: "e3", from: "hub", to: "t3", label: "c" }
        - { id: "e4", from: "hub", to: "t4", label: "d" }
"#,
    )?;
    let res = layout_page(
        &doc,
        "page_main",
        &LayoutOptions::default(),
        &ApproxTextMeasurer,
        &|| false,
    )?;
    assert!(res.quality.hard.is_clean(), "{:?}", res.quality.hard);
    assert_eq!(res.quality.edge_label_body_overlaps, 0);
    assert_eq!(res.quality.edge_label_label_overlaps, 0);

    for (eid, edge) in &res.edges {
        let pts = &edge.points;
        if edge.target_side == PortSide::Left && pts.len() >= 2 {
            let a = pts[pts.len() - 2];
            let b = pts[pts.len() - 1];
            assert!(
                b.x > a.x && b.y == a.y,
                "{eid} lost horizontal Left entry direction: {pts:?}"
            );
            assert!(
                seg_len(a, b) >= 16,
                "{eid} entry stub collapsed under 16px: {pts:?}"
            );
            let target_rect = res.nodes[&edge.effective_to].body_rect;
            for w in pts.windows(2) {
                let runs_along = w[0].x == target_rect.x
                    && w[1].x == target_rect.x
                    && w[0].y.min(w[1].y) < target_rect.bottom()
                    && w[0].y.max(w[1].y) > target_rect.y;
                assert!(
                    !runs_along,
                    "{eid} hugs target body_rect left border: {pts:?}"
                );
            }
        }
    }
    Ok(())
}
