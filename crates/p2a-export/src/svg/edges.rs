//! SVG edge path rendering, arrow markers, and edge label chips.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_layout::{
    EdgeRoute, LayoutResult, EDGE_LABEL_ASCENT, EDGE_LABEL_FONT_SIZE, EDGE_LABEL_LINE_HEIGHT,
};
use p2a_schema::layout::EdgeRoutingStyle;
use p2a_schema::{Edge, EdgeDirection, EdgeEmphasis};

use crate::svg_sanitize::{escape_attr, escape_text, is_safe_color};
use crate::theme::Theme;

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
            edge_svg.push_str(&render_edge(eid, route, sem, theme, options));
        }
    }
    edge_svg
}

/// Renders a smooth-step or orthogonal path from integer route points.
fn render_edge_path(points: &[(i32, i32)], routing: EdgeRoutingStyle) -> String {
    if points.len() < 2 {
        return String::new();
    }
    let mut out = String::new();
    let _ = write!(out, "M {} {}", points[0].0, points[0].1);

    if routing == EdgeRoutingStyle::SmoothStep {
        const R: i32 = 6;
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
    } else {
        for pt in &points[1..] {
            let _ = write!(out, " L {} {}", pt.0, pt.1);
        }
    }
    out
}

/// Renders one edge group: path + arrow markers + optional label chip.
fn render_edge(
    edge_id: &str,
    route: &EdgeRoute,
    sem: &Edge,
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

    let path = render_edge_path(&pts, options.edge_routing);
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
