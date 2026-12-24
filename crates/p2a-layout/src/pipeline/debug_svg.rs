//! Opt-in in-memory debug wireframe SVG renderer (`feature = "debug-svg"`).
//!
//! Strictly a developer inspection aid (D7, H8). NEVER performs file I/O, NEVER emits
//! `<foreignObject>`, and is NOT a production export format (that belongs to `p2a-export` in Phase 3).

use std::fmt::Write as _;

use crate::result::{LayoutResult, RouteOrigin};
use crate::text::{EDGE_LABEL_ASCENT, EDGE_LABEL_FONT_SIZE, EDGE_LABEL_LINE_HEIGHT};

/// Renders a deterministic wireframe SVG string in memory for visual geometry inspection.
pub fn render_debug_svg(result: &LayoutResult) -> String {
    let pad = 32;
    let vx = result.bounds.x.saturating_sub(pad);
    let vy = result.bounds.y.saturating_sub(pad);
    let vw = result.bounds.w.saturating_add(pad * 2).max(200);
    let vh = result.bounds.h.saturating_add(pad * 2).max(160);

    let mut out = String::with_capacity(4096);
    write_svg_header(&mut out, vx, vy, vw, vh);
    write_containers(&mut out, result);
    write_nodes(&mut out, result);
    write_annotations(&mut out, result);
    write_edges(&mut out, result);
    let _ = writeln!(out, "</svg>");
    out
}

fn write_svg_header(out: &mut String, vx: i32, vy: i32, vw: i32, vh: i32) {
    let _ = writeln!(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    let _ = writeln!(
        out,
        "<!-- GENERATED DEBUG WIREFRAME BY p2a-layout (NOT PRODUCTION EXPORT) -->"
    );
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{vx} {vy} {vw} {vh}\" width=\"{vw}\" height=\"{vh}\">"
    );
    let _ = writeln!(out, "  <defs>");
    let _ = writeln!(
        out,
        "    <marker id=\"arrow\" viewBox=\"0 0 10 10\" refX=\"9\" refY=\"5\" markerWidth=\"7\" markerHeight=\"7\" orient=\"auto-start-reverse\">"
    );
    let _ = writeln!(
        out,
        "      <path d=\"M 0 1 L 10 5 L 0 9 z\" fill=\"#334155\"/>"
    );
    let _ = writeln!(out, "    </marker>");
    let _ = writeln!(out, "  </defs>");
    let _ = writeln!(
        out,
        "  <rect x=\"{vx}\" y=\"{vy}\" width=\"{vw}\" height=\"{vh}\" fill=\"#ffffff\"/>"
    );
}

fn write_containers(out: &mut String, result: &LayoutResult) {
    // Draw containers ordered by depth (outermost first) then ID.
    let mut containers: Vec<_> = result.containers.values().collect();
    containers.sort_by(|a, b| a.depth.cmp(&b.depth).then_with(|| a.id.cmp(&b.id)));
    for c in containers {
        let (stroke, fill, dash) = match c.depth {
            0 => ("#232f3e", "#f8fafc", ""),
            1 => ("#8c4fff", "#faf5ff", ""),
            2 => ("#00a4a6", "#f0fdfa", ""),
            _ => ("#64748b", "#ffffff", " stroke-dasharray=\"6 4\""),
        };
        let r = c.outer_rect;
        let _ = writeln!(out, "  <g data-container-id=\"{}\">", escape_xml(&c.id));
        let _ = writeln!(
            out,
            "    <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"1.5\"{dash} rx=\"4\"/>",
            r.x, r.y, r.w, r.h
        );
        let hr = c.header_rect;
        let _ = writeln!(
            out,
            "    <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{stroke}\" fill-opacity=\"0.08\"/>",
            hr.x, hr.y, hr.w, hr.h
        );
        let tx = c.title_rect.x;
        let ty = c.title_rect.y.saturating_add(14);
        let _ = writeln!(
            out,
            "    <text x=\"{tx}\" y=\"{ty}\" font-family=\"sans-serif\" font-size=\"12\" font-weight=\"bold\" fill=\"{stroke}\">{}</text>",
            escape_xml(&c.id)
        );
        let _ = writeln!(out, "  </g>");
    }
}

fn write_nodes(out: &mut String, result: &LayoutResult) {
    // Draw nodes (body rect + label rect + wrapped text lines).
    for n in result.nodes.values() {
        let br = n.body_rect;
        let stroke = if n.pinned { "#dc2626" } else { "#1d4ed8" };
        let _ = writeln!(out, "  <g data-node-id=\"{}\">", escape_xml(&n.id));
        let _ = writeln!(
            out,
            "    <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#eff6ff\" stroke=\"{stroke}\" stroke-width=\"1.5\" rx=\"4\"/>",
            br.x, br.y, br.w, br.h
        );
        let _ = writeln!(
            out,
            "    <text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-family=\"monospace\" font-size=\"10\" fill=\"#1e3a8a\">{}</text>",
            br.center().x,
            br.center().y.saturating_add(3),
            escape_xml(&n.id)
        );
        if !n.label_rect.is_empty() {
            let lr = n.label_rect;
            let _ = writeln!(
                out,
                "    <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#cbd5e1\" stroke-width=\"0.75\" stroke-dasharray=\"2 2\"/>",
                lr.x, lr.y, lr.w, lr.h
            );
            let mut line_y = lr.y.saturating_add(12);
            for line in n.label_lines.iter().chain(n.subtitle_lines.iter()) {
                let _ = writeln!(
                    out,
                    "    <text x=\"{}\" y=\"{line_y}\" text-anchor=\"middle\" font-family=\"sans-serif\" font-size=\"11\" fill=\"#0f172a\">{}</text>",
                    lr.center().x,
                    escape_xml(line)
                );
                line_y = line_y.saturating_add(16);
            }
        }
        let _ = writeln!(out, "  </g>");
    }
}

fn write_annotations(out: &mut String, result: &LayoutResult) {
    for a in result.annotations.values() {
        let r = a.rect;
        let _ = writeln!(
            out,
            "  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#fef9c3\" stroke=\"#ca8a04\" stroke-width=\"1\" rx=\"2\"/>",
            r.x, r.y, r.w, r.h
        );
    }
}

fn write_edges(out: &mut String, result: &LayoutResult) {
    for e in result.edges.values() {
        if e.points.len() < 2 {
            continue;
        }
        let stroke = e.color.as_deref().unwrap_or(match e.origin {
            RouteOrigin::FallbackOrthogonal => "#ea580c",
            RouteOrigin::PinnedWaypoints => "#7c3aed",
            _ => "#334155",
        });
        let mut pts = String::new();
        for (idx, pt) in e.points.iter().enumerate() {
            if idx > 0 {
                pts.push(' ');
            }
            let _ = write!(pts, "{},{}", pt.x, pt.y);
        }
        let _ = writeln!(
            out,
            "  <polyline data-edge-id=\"{}\" points=\"{pts}\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"1.5\" marker-end=\"url(#arrow)\"/>",
            escape_xml(&e.id)
        );
        if let Some(lr) = e.label_rect {
            let _ = writeln!(
                out,
                "  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#ffffff\" fill-opacity=\"0.9\" stroke=\"#94a3b8\" stroke-width=\"0.75\"/>",
                lr.x, lr.y, lr.w, lr.h
            );
            let text_h = i32::try_from(e.label_lines.len())
                .unwrap_or(1)
                .saturating_mul(EDGE_LABEL_LINE_HEIGHT);
            let top_pad = lr.h.saturating_sub(text_h).max(0) / 2;
            let mut ly =
                lr.y.saturating_add(top_pad)
                    .saturating_add(EDGE_LABEL_ASCENT);
            for line in &e.label_lines {
                let _ = writeln!(
                    out,
                    "  <text x=\"{}\" y=\"{ly}\" text-anchor=\"middle\" font-family=\"sans-serif\" font-size=\"{EDGE_LABEL_FONT_SIZE}\" fill=\"#334155\">{}</text>",
                    lr.center().x,
                    escape_xml(line)
                );
                ly = ly.saturating_add(EDGE_LABEL_LINE_HEIGHT);
            }
        }
    }
}

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}
