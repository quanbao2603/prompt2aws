//! Pure SVG exporter: production-grade, self-contained, `<foreignObject>`-free.
//!
//! Every rendered group carries `data-p2a-id` / `data-p2a-kind` / `data-p2a-entry-id`
//! for traceability back to canonical topology (AGENTS.md §4).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_catalog::CatalogRegistry;
use p2a_layout::{EdgeRoute, IntRect, LayoutResult};
use p2a_schema::layout::{EdgeRoutingStyle, LabelPosition, ThemePreset};
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{ArchitectureDocument, Container, Edge, EdgeDirection, EdgeEmphasis, Node};

use crate::error::{export_error_codes, ExportError};
use crate::report::{verify_layout_matches_document, AssetProvenance, ExportOutput, ExportWarning};
use crate::svg_sanitize::{escape_attr, escape_text, is_safe_color, sanitize_icon_to_symbol};
use crate::theme::Theme;
use crate::{IconAssetProvider, EXPORTER_VERSION};

/// Options controlling pure SVG generation.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgExportOptions {
    pub theme: ThemePreset,
    pub edge_routing: EdgeRoutingStyle,
    /// Emit `data-p2a-*` traceability attributes.
    pub include_trace_attributes: bool,
}

impl Default for SvgExportOptions {
    fn default() -> Self {
        Self {
            theme: ThemePreset::AwsOfficial,
            edge_routing: EdgeRoutingStyle::Orthogonal,
            include_trace_attributes: true,
        }
    }
}

/// Resolved icon drawing strategy for one element.
enum IconDraw {
    Symbol { namespace: String },
    Badge { initials: String },
}

struct Ctx<'a> {
    theme: &'a Theme,
    options: &'a SvgExportOptions,
    warnings: Vec<ExportWarning>,
    symbols: BTreeMap<String, String>,
    icons_embedded: usize,
    icons_fallback: usize,
    lossy: bool,
}

impl Ctx<'_> {
    fn warn(&mut self, code: &str, id: Option<&str>, message: String) {
        self.warnings.push(ExportWarning::warning(
            code,
            id.map(str::to_string),
            message,
        ));
    }
}

/// Deterministic 8-hex-digit namespace token derived from a stable input.
fn namespace_token(input: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(input.as_bytes());
    hex::encode(&digest[..4])
}

/// Deterministic fallback initials when no icon asset is available.
fn initials_for(label: &str, aka: Option<&str>) -> String {
    if let Some(aka) = aka.filter(|a| !a.trim().is_empty()) {
        return aka.trim().to_ascii_uppercase().chars().take(3).collect();
    }
    let words: Vec<&str> = label
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_' || c == '/')
        .filter(|w| !w.is_empty())
        .collect();
    match words.len() {
        0 => "?".to_string(),
        1 => words[0]
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(2)
            .collect::<String>()
            .to_ascii_uppercase(),
        _ => words
            .iter()
            .take(3)
            .filter_map(|w| w.chars().next())
            .collect::<String>()
            .to_ascii_uppercase(),
    }
}

/// Resolves the icon drawing strategy for a semantic element.
fn resolve_icon(
    ctx: &mut Ctx<'_>,
    assets: &dyn IconAssetProvider,
    element_id: &str,
    label: &str,
    asset_path: Option<&str>,
    aka: Option<&str>,
) -> IconDraw {
    let Some(path) = asset_path else {
        ctx.icons_fallback += 1;
        ctx.warn(
            export_error_codes::ICON_FALLBACK_USED,
            Some(element_id),
            format!("no icon asset path for '{element_id}'; rendered fallback badge"),
        );
        return IconDraw::Badge {
            initials: initials_for(label, aka),
        };
    };

    let Some(bytes) = assets.load_svg_bytes(path) else {
        ctx.icons_fallback += 1;
        ctx.warn(
            export_error_codes::ICON_FALLBACK_USED,
            Some(element_id),
            format!("icon asset '{path}' unavailable; rendered fallback badge"),
        );
        return IconDraw::Badge {
            initials: initials_for(label, aka),
        };
    };

    let raw = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => {
            ctx.icons_fallback += 1;
            ctx.warn(
                export_error_codes::ICON_FALLBACK_USED,
                Some(element_id),
                format!("icon asset '{path}' is not valid UTF-8; rendered fallback badge"),
            );
            return IconDraw::Badge {
                initials: initials_for(label, aka),
            };
        }
    };

    let namespace = namespace_token(path);
    match sanitize_icon_to_symbol(&raw, &namespace) {
        Ok(sanitized) => {
            ctx.icons_embedded += 1;
            ctx.symbols
                .insert(namespace.clone(), sanitized.symbol_markup);
            IconDraw::Symbol { namespace }
        }
        Err(err) => {
            ctx.icons_fallback += 1;
            ctx.lossy = true;
            ctx.warn(
                export_error_codes::ICON_ASSET_UNSAFE,
                Some(element_id),
                format!("icon '{path}' rejected ({err}); rendered fallback badge"),
            );
            IconDraw::Badge {
                initials: initials_for(label, aka),
            }
        }
    }
}

/// Renders an icon (or fallback badge) into markup at the given rectangle.
fn render_icon(ctx: &Ctx<'_>, icon: &IconDraw, rect: IntRect) -> String {
    let mut out = String::new();
    match icon {
        IconDraw::Symbol { namespace } => {
            let _ = write!(
                out,
                "<use href=\"#sym-{namespace}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/>",
                rect.x, rect.y, rect.w, rect.h
            );
        }
        IconDraw::Badge { initials } => {
            let cx = rect.x + rect.w / 2;
            let cy = rect.y + rect.h / 2;
            let radius = (rect.w.min(rect.h) / 2).max(4);
            let font = (radius * 3 / 4).max(8);
            let _ = write!(
                out,
                "<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{radius}\" fill=\"{}\" stroke=\"{}\" \
                 stroke-width=\"1\"/><text x=\"{cx}\" y=\"{}\" text-anchor=\"middle\" \
                 font-family=\"sans-serif\" font-size=\"{font}\" fill=\"{}\">{}</text>",
                ctx.theme.fallback_badge_fill,
                ctx.theme.node_body_stroke,
                cy + font / 3,
                ctx.theme.node_label,
                escape_text(initials)
            );
        }
    }
    out
}

/// Renders multi-line text as SVG `<text>` + `<tspan>` (never `<foreignObject>`).
#[allow(clippy::too_many_arguments)]
fn render_lines(
    lines: &[String],
    x: i32,
    start_y: i32,
    line_height: i32,
    font_size: i32,
    fill: &str,
    weight: &str,
    centered: bool,
) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let anchor = if centered { "middle" } else { "start" };
    let mut out = String::new();
    let _ = write!(
        out,
        "<text x=\"{x}\" y=\"{start_y}\" text-anchor=\"{anchor}\" font-family=\"sans-serif\" \
         font-size=\"{font_size}\" font-weight=\"{weight}\" fill=\"{fill}\">"
    );
    for (idx, line) in lines.iter().enumerate() {
        let dy = if idx == 0 { 0 } else { line_height };
        let _ = write!(
            out,
            "<tspan x=\"{x}\" dy=\"{dy}\">{}</tspan>",
            escape_text(line)
        );
    }
    out.push_str("</text>");
    out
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

/// Computes the label anchor `(x, start_y, centered)` for a node label placement.
fn label_anchor(rect: IntRect, position: LabelPosition) -> (i32, i32, bool) {
    match position {
        LabelPosition::Bottom | LabelPosition::Top => (rect.x + rect.w / 2, rect.y + 12, true),
        LabelPosition::Right | LabelPosition::Left => (rect.x, rect.y + 12, false),
    }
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
    let mut out = format!(
        "<g{trace}><path d=\"{path}\" fill=\"none\" stroke=\"{stroke}\" \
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
             fill-opacity=\"0.85\" rx=\"2\"/>",
            lr.x - 2,
            lr.y - 2,
            lr.w + 4,
            lr.h + 4,
            theme.background
        );
        out.push_str(&render_lines(
            &route.label_lines,
            lr.x + lr.w / 2,
            lr.y + 11,
            12,
            10,
            fill,
            "400",
            true,
        ));
    }

    out.push_str("</g>");
    out
}

/// Builds the provenance block carried by every export artifact.
fn provenance(
    doc: &ArchitectureDocument,
    layout: &LayoutResult,
    catalog_content_hash: Option<String>,
    asset_mode: &str,
    icons_embedded: usize,
    icons_fallback: usize,
) -> AssetProvenance {
    AssetProvenance {
        exporter_version: EXPORTER_VERSION.to_string(),
        document_id: doc.meta.id.clone(),
        document_revision: doc.document_revision,
        page_id: layout.page_id.clone(),
        topology_fingerprint: layout.topology_fingerprint.clone(),
        full_fingerprint: layout.full_fingerprint.clone(),
        layout_version: layout.layout_version,
        options_hash: layout.options_hash.clone(),
        catalog_content_hash,
        asset_mode: asset_mode.to_string(),
        icons_embedded,
        icons_fallback,
    }
}

/// Renders all containers, outermost first so nested frames layer correctly.
fn render_containers(
    ctx: &mut Ctx<'_>,
    assets: &dyn IconAssetProvider,
    layout: &LayoutResult,
    containers_by_id: &BTreeMap<&str, &Container>,
) -> String {
    let mut order: Vec<&String> = layout.containers.keys().collect();
    order.sort_by_key(|id| {
        let depth = layout
            .containers
            .get(*id)
            .map(|c| c.depth)
            .unwrap_or_default();
        (depth, (*id).clone())
    });

    let mut out = String::new();
    for cid in order {
        let Some(cg) = layout.containers.get(cid) else {
            continue;
        };
        let Some(sem) = containers_by_id.get(cg.id.as_str()) else {
            continue;
        };
        let style = ctx.theme.kind_style(&sem.kind, sem.border_style);
        let dash_attr = match style.dash {
            Some(d) => format!(" stroke-dasharray=\"{d}\""),
            None => String::new(),
        };
        let trace = if ctx.options.include_trace_attributes {
            format!(
                " data-p2a-id=\"{}\" data-p2a-kind=\"container\" data-p2a-container-kind=\"{}\"",
                escape_attr(&cg.id),
                escape_attr(sem.kind.as_str())
            )
        } else {
            String::new()
        };

        let _ = write!(
            out,
            "<g{trace}><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"6\" ry=\"6\" \
             fill=\"{}\" fill-opacity=\"0.55\" stroke=\"{}\" stroke-width=\"1.6\"{dash_attr}/>",
            cg.outer_rect.x,
            cg.outer_rect.y,
            cg.outer_rect.w,
            cg.outer_rect.h,
            style.fill,
            style.stroke
        );

        if !cg.collapsed {
            let icon = resolve_icon(
                ctx,
                assets,
                &cg.id,
                &sem.label,
                sem.icon_ref.as_ref().and_then(|i| i.asset.as_deref()),
                None,
            );
            if let Some(icon_rect) = cg.icon_rect {
                out.push_str(&render_icon(ctx, &icon, icon_rect));
            }
            let title_x = cg.header_rect.x;
            let title_y = cg.header_rect.y + cg.header_rect.h * 3 / 4;
            let _ = write!(
                out,
                "<text x=\"{title_x}\" y=\"{title_y}\" font-family=\"sans-serif\" font-size=\"12\" \
                 font-weight=\"600\" fill=\"{}\">{}</text>",
                style.text,
                escape_text(&sem.label)
            );
            if let Some(subtitle) = &sem.subtitle {
                let y = title_y + 13;
                let _ = write!(
                    out,
                    "<text x=\"{title_x}\" y=\"{y}\" font-family=\"sans-serif\" font-size=\"10\" \
                     fill=\"{}\">{}</text>",
                    ctx.theme.node_subtitle,
                    escape_text(subtitle)
                );
            }
        }
        out.push_str("</g>");
    }
    out
}

/// Renders all nodes with icons, labels, and subtitles.
fn render_nodes(
    ctx: &mut Ctx<'_>,
    assets: &dyn IconAssetProvider,
    layout: &LayoutResult,
    nodes_by_id: &BTreeMap<&str, &Node>,
    registry: &CatalogRegistry,
) -> String {
    let mut out = String::new();
    for (nid, ng) in &layout.nodes {
        let Some(sem) = nodes_by_id.get(nid.as_str()) else {
            continue;
        };
        let entry_id = sem.catalog_ref.as_ref().map(|c| c.entry_id.clone());
        let catalog_entry = entry_id.as_deref().and_then(|id| registry.get(id));
        let aka = catalog_entry.and_then(|e| e.aka.clone());
        let asset_path = sem
            .icon_ref
            .as_ref()
            .and_then(|i| i.asset.clone())
            .or_else(|| sem.catalog_ref.as_ref().and_then(|c| c.asset.clone()))
            .or_else(|| catalog_entry.map(|e| e.asset.clone()));

        let trace = if ctx.options.include_trace_attributes {
            match &entry_id {
                Some(eid) => format!(
                    " data-p2a-id=\"{}\" data-p2a-kind=\"node\" data-p2a-entry-id=\"{}\"",
                    escape_attr(nid),
                    escape_attr(eid)
                ),
                None => format!(
                    " data-p2a-id=\"{}\" data-p2a-kind=\"node\"",
                    escape_attr(nid)
                ),
            }
        } else {
            String::new()
        };

        let icon = resolve_icon(
            ctx,
            assets,
            nid,
            &sem.label,
            asset_path.as_deref(),
            aka.as_deref(),
        );

        let _ = write!(out, "<g{trace}>");
        out.push_str(&render_icon(ctx, &icon, ng.body_rect));

        if !ng.label_lines.is_empty() {
            let (cx, sy, centered) = label_anchor(ng.label_rect, ng.label_position);
            out.push_str(&render_lines(
                &ng.label_lines,
                cx,
                sy,
                14,
                11,
                &ctx.theme.node_label,
                "500",
                centered,
            ));
        }
        if !ng.subtitle_lines.is_empty() {
            let (cx, sy, centered) = label_anchor(ng.label_rect, ng.label_position);
            let offset = 13 * ng.label_lines.len() as i32;
            out.push_str(&render_lines(
                &ng.subtitle_lines,
                cx,
                sy + offset,
                13,
                10,
                &ctx.theme.node_subtitle,
                "400",
                centered,
            ));
        }
        out.push_str("</g>");
    }
    out
}

/// Renders all annotations.
fn render_annotations(layout: &LayoutResult, theme: &Theme, options: &SvgExportOptions) -> String {
    let mut out = String::new();
    for (aid, ag) in &layout.annotations {
        let trace = if options.include_trace_attributes {
            format!(
                " data-p2a-id=\"{}\" data-p2a-kind=\"annotation\"",
                escape_attr(aid)
            )
        } else {
            String::new()
        };
        let _ = write!(
            out,
            "<g{trace}><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"4\" fill=\"{}\" \
             stroke=\"{}\" stroke-width=\"1\"/>",
            ag.rect.x,
            ag.rect.y,
            ag.rect.w,
            ag.rect.h,
            theme.annotation_fill,
            theme.annotation_stroke
        );
        out.push_str(&render_lines(
            &ag.lines,
            ag.rect.x + ag.rect.w / 2,
            ag.rect.y + 14,
            13,
            10,
            &theme.annotation_text,
            "400",
            true,
        ));
        out.push_str("</g>");
    }
    out
}

/// Exports one page as a self-contained production SVG document.
///
/// `layout` must be the layout result for `layout.page_id` produced from `doc`;
/// the exporter never recomputes geometry and never mutates the document.
pub fn export_svg(
    doc: &ArchitectureDocument,
    layout: &LayoutResult,
    registry: &CatalogRegistry,
    assets: &dyn IconAssetProvider,
    options: &SvgExportOptions,
) -> Result<ExportOutput, ExportError> {
    let page = doc
        .pages
        .iter()
        .find(|p| p.id == layout.page_id)
        .ok_or_else(|| ExportError::InvalidInput {
            reason: format!("page '{}' not found in document", layout.page_id),
        })?;

    verify_layout_matches_document(doc, layout)?;

    let theme = Theme::for_preset(options.theme);
    let mut ctx = Ctx {
        theme: &theme,
        options,
        warnings: Vec::new(),
        symbols: BTreeMap::new(),
        icons_embedded: 0,
        icons_fallback: 0,
        lossy: false,
    };

    let nodes_by_id: BTreeMap<&str, &Node> = page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    let containers_by_id: BTreeMap<&str, &Container> = page
        .topology
        .containers
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    let edges_by_id: BTreeMap<&str, &Edge> = page
        .topology
        .edges
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();

    let container_svg = render_containers(&mut ctx, assets, layout, &containers_by_id);
    let node_svg = render_nodes(&mut ctx, assets, layout, &nodes_by_id, registry);

    let mut edge_svg = String::new();
    for (eid, route) in &layout.edges {
        if let Some(sem) = edges_by_id.get(eid.as_str()) {
            edge_svg.push_str(&render_edge(eid, route, sem, &theme, options));
        }
    }

    let annotation_svg = render_annotations(layout, &theme, options);

    let mut defs = String::from("<defs>");
    let _ = write!(
        defs,
        "<marker id=\"p2a-arrow\" viewBox=\"0 0 10 10\" refX=\"9\" refY=\"5\" markerWidth=\"7\" \
         markerHeight=\"7\" orient=\"auto-start-reverse\">\
         <path d=\"M 0 0 L 10 5 L 0 10 z\" fill=\"{}\"/></marker>\
         <marker id=\"p2a-arrow-start\" viewBox=\"0 0 10 10\" refX=\"1\" refY=\"5\" \
         markerWidth=\"7\" markerHeight=\"7\" orient=\"auto-start-reverse\">\
         <path d=\"M 10 0 L 0 5 L 10 10 z\" fill=\"{}\"/></marker>",
        theme.edge_stroke, theme.edge_stroke
    );
    for markup in ctx.symbols.values() {
        defs.push_str(markup);
    }
    defs.push_str("</defs>");

    let pad = 16;
    let bounds = layout.bounds;
    let vx = bounds.x.saturating_sub(pad);
    let vy = bounds.y.saturating_sub(pad);
    let width = bounds.w.saturating_add(pad * 2).max(1);
    let height = bounds.h.saturating_add(pad * 2).max(1);
    let mut svg = String::new();
    svg.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = write!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"{vx} {vy} {width} {height}\" data-p2a-page=\"{}\" \
         data-p2a-exporter=\"{EXPORTER_VERSION}\" data-p2a-layout-version=\"{}\">",
        escape_attr(&layout.page_id),
        layout.layout_version
    );
    let _ = write!(
        svg,
        "<rect x=\"{vx}\" y=\"{vy}\" width=\"{width}\" height=\"{height}\" fill=\"{}\"/>",
        theme.background
    );
    svg.push_str(&defs);
    svg.push_str(&container_svg);
    svg.push_str(&edge_svg);
    svg.push_str(&node_svg);
    svg.push_str(&annotation_svg);
    svg.push_str("</svg>\n");

    let icons_embedded = ctx.icons_embedded;
    let icons_fallback = ctx.icons_fallback;
    let lossy = ctx.lossy;
    let mut warnings = ctx.warnings;

    if icons_fallback > 0 {
        warnings.push(ExportWarning::warning(
            "EXPORT_ICON_FALLBACK_SUMMARY",
            None,
            format!(
                "{icons_fallback} element(s) used fallback badges; output is NOT a complete \
                 official AWS icon rendering"
            ),
        ));
    }

    let fidelity = if lossy {
        ExportFidelity::Lossy
    } else {
        ExportFidelity::Lossless
    };

    Ok(ExportOutput {
        format: "svg".to_string(),
        mime_type: "image/svg+xml".to_string(),
        bytes: svg.into_bytes(),
        fidelity,
        provenance: provenance(
            doc,
            layout,
            Some(registry.catalog().content_hash.clone()),
            registry.asset_mode().as_str(),
            icons_embedded,
            icons_fallback,
        ),
        warnings,
    })
}
