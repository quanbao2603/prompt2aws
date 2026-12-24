//! SVG edge path rendering, arrow markers, and edge label chips.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_layout::{
    EdgeRoute, IntRect, LayoutResult, RouteOrigin, EDGE_LABEL_ASCENT, EDGE_LABEL_FONT_SIZE,
    EDGE_LABEL_LINE_HEIGHT,
};
use p2a_schema::layout::EdgeRoutingStyle;
use p2a_schema::{Edge, EdgeDirection, EdgeEmphasis};

use crate::style::theme::Theme;
use crate::svg::sanitize::{escape_attr, escape_text, is_safe_color};

use super::{render_lines, SvgExportOptions, TextBlock};

/// Renders all visible edges in deterministic `LayoutResult` key order.
pub(super) fn render_edges(
    layout: &LayoutResult,
    edges_by_id: &BTreeMap<&str, &Edge>,
    theme: &Theme,
    options: &SvgExportOptions,
) -> String {
    let mut edge_svg = String::new();
    for (eid, route) in &layout.edges {
        if let Some(sem) = edges_by_id.get(eid.as_str()) {
            edge_svg.push_str(&render_edge(eid, route, sem, layout, theme, options));
        }
    }
    edge_svg
}

fn fmt_coord(v: f64) -> String {
    let rounded = (v * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 0.005 {
        format!("{}", rounded.round() as i32)
    } else {
        let mut s = format!("{rounded:.2}");
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
        s
    }
}

fn render_orthogonal_path(points: &[(i32, i32)]) -> String {
    let mut out = String::new();
    let _ = write!(out, "M {} {}", points[0].0, points[0].1);
    for pt in &points[1..] {
        let _ = write!(out, " L {} {}", pt.0, pt.1);
    }
    out
}

fn render_smooth_step_path(points: &[(i32, i32)]) -> String {
    const R: i32 = 6;
    let mut out = String::new();
    let _ = write!(out, "M {} {}", points[0].0, points[0].1);
    for win in points.windows(3) {
        let (a, b, c) = (win[0], win[1], win[2]);
        let in_len = (b.0 - a.0).abs() + (b.1 - a.1).abs();
        let out_len = (c.0 - b.0).abs() + (c.1 - b.1).abs();
        if in_len == 0 || out_len == 0 {
            let _ = write!(out, " L {} {}", b.0, b.1);
            continue;
        }
        let r = R.min(in_len / 2).min(out_len / 2);
        let dx_in = (b.0 - a.0).signum();
        let dy_in = (b.1 - a.1).signum();
        let dx_out = (c.0 - b.0).signum();
        let dy_out = (c.1 - b.1).signum();
        let _ = write!(
            out,
            " L {} {} Q {} {} {} {}",
            b.0 - dx_in * r,
            b.1 - dy_in * r,
            b.0,
            b.1,
            b.0 + dx_out * r,
            b.1 + dy_out * r
        );
    }
    let last = points[points.len() - 1];
    let _ = write!(out, " L {} {}", last.0, last.1);
    out
}

fn collect_edge_obstacles(layout: &LayoutResult, route: &EdgeRoute) -> Vec<IntRect> {
    let mut obstacles = Vec::new();
    for n in layout.nodes.values() {
        if n.id == route.effective_from || n.id == route.effective_to {
            continue;
        }
        if !n.body_rect.is_empty() {
            obstacles.push(n.body_rect);
        }
        if !n.label_rect.is_empty() {
            obstacles.push(n.label_rect);
        }
    }
    for a in layout.annotations.values() {
        if !a.rect.is_empty() {
            obstacles.push(a.rect);
        }
    }
    obstacles
}

type FPoint = (f64, f64);
type FSegment = (FPoint, FPoint);

fn segment_hits_rect_interior(a: FPoint, b: FPoint, r: IntRect) -> bool {
    if r.w <= 0 || r.h <= 0 {
        return false;
    }
    let rx0 = f64::from(r.x);
    let ry0 = f64::from(r.y);
    let rx1 = f64::from(r.right());
    let ry1 = f64::from(r.bottom());
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;
    for (p, q) in [
        (-dx, a.0 - rx0),
        (dx, rx1 - a.0),
        (-dy, a.1 - ry0),
        (dy, ry1 - a.1),
    ] {
        if p.abs() < 1e-9 {
            if q <= 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return false;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return false;
                }
                t1 = t1.min(t);
            }
        }
    }
    if t0 >= t1 - 1e-6 {
        return false;
    }
    let tm = (t0 + t1) * 0.5;
    let mx = a.0 + dx * tm;
    let my = a.1 + dy * tm;
    mx > rx0 + 0.5 && mx < rx1 - 0.5 && my > ry0 + 0.5 && my < ry1 - 0.5
}

fn segments_hit_any_obstacle(segments: &[FSegment], obstacles: &[IntRect]) -> bool {
    segments.iter().any(|&(a, b)| {
        obstacles
            .iter()
            .any(|&r| segment_hits_rect_interior(a, b, r))
    })
}

fn eval_cubic(p0: FPoint, p1: FPoint, p2: FPoint, p3: FPoint, t: f64) -> FPoint {
    let u = 1.0 - t;
    let u2 = u * u;
    let t2 = t * t;
    let w0 = u2 * u;
    let w1 = 3.0 * u2 * t;
    let w2 = 3.0 * u * t2;
    let w3 = t2 * t;
    (
        w0 * p0.0 + w1 * p1.0 + w2 * p2.0 + w3 * p3.0,
        w0 * p0.1 + w1 * p1.1 + w2 * p2.1 + w3 * p3.1,
    )
}

fn build_bezier_path(points: &[(i32, i32)], max_radius: f64) -> (String, Vec<FSegment>) {
    if points.len() == 2 {
        let p0 = (f64::from(points[0].0), f64::from(points[0].1));
        let p3 = (f64::from(points[1].0), f64::from(points[1].1));
        let dx = p3.0 - p0.0;
        let dy = p3.1 - p0.1;
        let cp1 = (p0.0 + dx / 3.0, p0.1 + dy / 3.0);
        let cp2 = (p0.0 + 2.0 * dx / 3.0, p0.1 + 2.0 * dy / 3.0);
        let path = format!(
            "M {} {} C {} {} {} {} {} {}",
            points[0].0,
            points[0].1,
            fmt_coord(cp1.0),
            fmt_coord(cp1.1),
            fmt_coord(cp2.0),
            fmt_coord(cp2.1),
            points[1].0,
            points[1].1
        );
        return (path, vec![(p0, p3)]);
    }

    let mut out = format!("M {} {}", points[0].0, points[0].1);
    let mut chords: Vec<FSegment> = Vec::new();
    let mut cursor = (f64::from(points[0].0), f64::from(points[0].1));

    for win in points.windows(3) {
        let (a, b, c) = (win[0], win[1], win[2]);
        let v1x = f64::from(b.0 - a.0);
        let v1y = f64::from(b.1 - a.1);
        let v2x = f64::from(c.0 - b.0);
        let v2y = f64::from(c.1 - b.1);
        let len1 = v1x.hypot(v1y);
        let len2 = v2x.hypot(v2y);
        let r = max_radius.min(len1 * 0.5).min(len2 * 0.5);
        let bf = (f64::from(b.0), f64::from(b.1));
        if r <= 0.5 || len1 < 1e-6 || len2 < 1e-6 {
            let _ = write!(out, " L {} {}", b.0, b.1);
            chords.push((cursor, bf));
            cursor = bf;
            continue;
        }
        let entry = (bf.0 - (v1x / len1) * r, bf.1 - (v1y / len1) * r);
        let exit = (bf.0 + (v2x / len2) * r, bf.1 + (v2y / len2) * r);
        let cp1 = (
            entry.0 + (bf.0 - entry.0) * 0.6,
            entry.1 + (bf.1 - entry.1) * 0.6,
        );
        let cp2 = (
            exit.0 + (bf.0 - exit.0) * 0.6,
            exit.1 + (bf.1 - exit.1) * 0.6,
        );

        if (cursor.0 - entry.0).abs() > 0.01 || (cursor.1 - entry.1).abs() > 0.01 {
            let _ = write!(out, " L {} {}", fmt_coord(entry.0), fmt_coord(entry.1));
            chords.push((cursor, entry));
        }
        let _ = write!(
            out,
            " C {} {} {} {} {} {}",
            fmt_coord(cp1.0),
            fmt_coord(cp1.1),
            fmt_coord(cp2.0),
            fmt_coord(cp2.1),
            fmt_coord(exit.0),
            fmt_coord(exit.1)
        );
        let mut prev = entry;
        for step in 1..=8 {
            let next = eval_cubic(entry, cp1, cp2, exit, f64::from(step) / 8.0);
            chords.push((prev, next));
            prev = next;
        }
        cursor = exit;
    }

    let last_pt = points[points.len() - 1];
    let last = (f64::from(last_pt.0), f64::from(last_pt.1));
    if (cursor.0 - last.0).abs() > 0.01 || (cursor.1 - last.1).abs() > 0.01 {
        let _ = write!(out, " L {} {}", last_pt.0, last_pt.1);
        chords.push((cursor, last));
    }
    (out, chords)
}

/// Renders an edge path according to `routing`, ensuring curves and straight lines never pierce nodes/annotations.
fn render_edge_path(
    points: &[(i32, i32)],
    routing: EdgeRoutingStyle,
    origin: RouteOrigin,
    obstacles: &[IntRect],
) -> String {
    if points.len() < 2 {
        return String::new();
    }
    match routing {
        EdgeRoutingStyle::Orthogonal => render_orthogonal_path(points),
        EdgeRoutingStyle::SmoothStep => render_smooth_step_path(points),
        EdgeRoutingStyle::Straight => {
            if points.len() == 2 || matches!(origin, RouteOrigin::PinnedWaypoints) {
                return render_orthogonal_path(points);
            }
            let first = points[0];
            let last = points[points.len() - 1];
            let seg = [(
                (f64::from(first.0), f64::from(first.1)),
                (f64::from(last.0), f64::from(last.1)),
            )];
            if !segments_hit_any_obstacle(&seg, obstacles) {
                format!("M {} {} L {} {}", first.0, first.1, last.0, last.1)
            } else {
                render_smooth_step_path(points)
            }
        }
        EdgeRoutingStyle::Bezier => {
            for max_r in [40.0_f64, 20.0_f64] {
                let (path, chords) = build_bezier_path(points, max_r);
                if !segments_hit_any_obstacle(&chords, obstacles) {
                    return path;
                }
            }
            render_smooth_step_path(points)
        }
    }
}

/// Renders one edge group: path + arrow markers + optional label chip.
fn render_edge(
    edge_id: &str,
    route: &EdgeRoute,
    sem: &Edge,
    layout: &LayoutResult,
    theme: &Theme,
    options: &SvgExportOptions,
) -> String {
    let pts: Vec<(i32, i32)> = route.points.iter().map(|p| (p.x, p.y)).collect();
    if pts.len() < 2 {
        return String::new();
    }

    let style = sem.style.clone().unwrap_or_default();
    let emphasis = style.emphasis.unwrap_or(EdgeEmphasis::Normal);
    let mut stroke = theme.edge_stroke.clone();
    let mut width = 1.4_f32;
    match emphasis {
        EdgeEmphasis::Primary => width = 2.2,
        EdgeEmphasis::Muted => {
            stroke = theme.edge_muted.clone();
            width = 1.2;
        }
        EdgeEmphasis::Normal => {}
    }
    if let Some(color) = route.color.as_deref().filter(|c| is_safe_color(c)) {
        stroke = color.to_string();
    }

    let dash = if style.dashed {
        " stroke-dasharray=\"6 4\""
    } else {
        ""
    };
    let (marker_start, marker_end) = match sem.direction {
        EdgeDirection::OneWay => (String::new(), " marker-end=\"url(#p2a-arrow)\"".to_string()),
        EdgeDirection::Bidirectional => (
            " marker-start=\"url(#p2a-arrow-start)\"".to_string(),
            " marker-end=\"url(#p2a-arrow)\"".to_string(),
        ),
        EdgeDirection::None => (String::new(), String::new()),
    };

    let trace = if options.include_trace_attributes {
        format!(
            " data-p2a-id=\"{}\" data-p2a-kind=\"edge\"",
            escape_attr(edge_id)
        )
    } else {
        String::new()
    };

    let effective_routing = route.routing_style.unwrap_or(options.edge_routing);
    let obstacles = if matches!(
        effective_routing,
        EdgeRoutingStyle::Bezier | EdgeRoutingStyle::Straight
    ) {
        collect_edge_obstacles(layout, route)
    } else {
        Vec::new()
    };
    let path = render_edge_path(&pts, effective_routing, route.origin, &obstacles);
    let mut out = format!("<g{trace}>");
    if let Some(label) = sem.label.as_deref().filter(|s| !s.trim().is_empty()) {
        let _ = write!(out, "<title>{}</title>", escape_text(label));
    }
    if let Some(desc) = sem.description.as_deref().filter(|s| !s.trim().is_empty()) {
        let _ = write!(out, "<desc>{}</desc>", escape_text(desc));
    }
    let _ = write!(
        out,
        "<path d=\"{path}\" fill=\"none\" stroke=\"{stroke}\" \
         stroke-width=\"{width}\"{dash}{marker_start}{marker_end}/>"
    );

    if let (false, Some(lr)) = (route.label_lines.is_empty(), route.label_rect) {
        let fill = route
            .color
            .as_deref()
            .filter(|c| is_safe_color(c))
            .unwrap_or(theme.edge_label.as_str());
        let _ = write!(
            out,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\" \
             fill-opacity=\"0.9\" stroke=\"{}\" stroke-width=\"0.75\" rx=\"2\"/>",
            lr.x, lr.y, lr.w, lr.h, theme.background, theme.edge_muted
        );
        let text_block_h = i32::try_from(route.label_lines.len())
            .unwrap_or(1)
            .saturating_mul(EDGE_LABEL_LINE_HEIGHT);
        let top_pad = lr.h.saturating_sub(text_block_h).max(0) / 2;
        let start_y =
            lr.y.saturating_add(top_pad)
                .saturating_add(EDGE_LABEL_ASCENT);
        out.push_str(&render_lines(
            &route.label_lines,
            &TextBlock {
                x: lr.x + lr.w / 2,
                start_y,
                line_height: EDGE_LABEL_LINE_HEIGHT,
                font_size: EDGE_LABEL_FONT_SIZE,
                fill,
                weight: "400",
                centered: true,
            },
        ));
    }

    out.push_str("</g>");
    out
}
