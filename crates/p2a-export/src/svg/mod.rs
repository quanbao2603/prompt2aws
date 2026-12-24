//! Pure SVG exporter: production-grade, self-contained, `<foreignObject>`-free.
//!
//! Every rendered group carries `data-p2a-id` / `data-p2a-kind` / `data-p2a-entry-id`
//! for traceability back to canonical topology (AGENTS.md §4).

mod containers;
mod defs;
mod edges;
mod nodes;
pub mod sanitize;

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_catalog::CatalogRegistry;
use p2a_layout::LayoutResult;
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{ArchitectureDocument, Container, Edge, Node};

use crate::error::ExportError;
use crate::report::{verify_layout_matches_document, AssetProvenance, ExportOutput, ExportWarning};
use crate::style::theme::Theme;
use crate::svg::sanitize::{escape_attr, escape_text};
use crate::{IconAssetProvider, EXPORTER_VERSION};

use self::containers::{render_annotations, render_containers};
use self::defs::render_defs;
use self::edges::render_edges;
use self::nodes::render_nodes;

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

pub(super) struct Ctx<'a> {
    pub theme: &'a Theme,
    pub options: &'a SvgExportOptions,
    pub warnings: Vec<ExportWarning>,
    pub symbols: BTreeMap<String, String>,
    pub icons_embedded: usize,
    pub icons_fallback: usize,
    pub lossy: bool,
}

impl Ctx<'_> {
    pub(super) fn warn(&mut self, code: &str, id: Option<&str>, message: String) {
        self.warnings.push(ExportWarning::warning(
            code,
            id.map(str::to_string),
            message,
        ));
    }
}

pub(super) struct TextBlock<'a> {
    pub x: i32,
    pub start_y: i32,
    pub line_height: i32,
    pub font_size: i32,
    pub fill: &'a str,
    pub weight: &'a str,
    pub centered: bool,
}

/// Renders multi-line text as SVG `<text>` + `<tspan>` (never `<foreignObject>`).
pub(super) fn render_lines(lines: &[String], style: &TextBlock<'_>) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let anchor = if style.centered { "middle" } else { "start" };
    let mut out = String::new();
    let _ = write!(
        out,
        "<text x=\"{}\" y=\"{}\" text-anchor=\"{anchor}\" font-family=\"sans-serif\" \
         font-size=\"{}\" font-weight=\"{}\" fill=\"{}\">",
        style.x, style.start_y, style.font_size, style.weight, style.fill
    );
    for (idx, line) in lines.iter().enumerate() {
        let dy = if idx == 0 { 0 } else { style.line_height };
        let _ = write!(
            out,
            "<tspan x=\"{}\" dy=\"{dy}\">{}</tspan>",
            style.x,
            escape_text(line)
        );
    }
    out.push_str("</text>");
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

    let container_svg = render_containers(&mut ctx, assets, layout, &containers_by_id, registry);
    let node_svg = render_nodes(&mut ctx, assets, layout, &nodes_by_id, registry);
    let edge_svg = render_edges(layout, &edges_by_id, &theme, options);
    let annotation_svg = render_annotations(layout, &theme, options);
    let defs = render_defs(&theme, &ctx.symbols);

    let svg = assemble_svg_document(
        layout,
        &theme,
        &SvgLayers {
            defs: &defs,
            containers: &container_svg,
            edges: &edge_svg,
            nodes: &node_svg,
            annotations: &annotation_svg,
        },
    );

    let mut warnings = ctx.warnings;
    if ctx.icons_fallback > 0 {
        warnings.push(ExportWarning::warning(
            "EXPORT_ICON_FALLBACK_SUMMARY",
            None,
            format!(
                "{} element(s) used fallback badges; output is NOT a complete \
                 official AWS icon rendering",
                ctx.icons_fallback
            ),
        ));
    }

    let fidelity = if ctx.lossy {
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
            ctx.icons_embedded,
            ctx.icons_fallback,
        ),
        warnings,
    })
}

struct SvgLayers<'a> {
    defs: &'a str,
    containers: &'a str,
    edges: &'a str,
    nodes: &'a str,
    annotations: &'a str,
}

fn assemble_svg_document(layout: &LayoutResult, theme: &Theme, layers: &SvgLayers<'_>) -> String {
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
    svg.push_str(layers.defs);
    svg.push_str(layers.containers);
    svg.push_str(layers.edges);
    svg.push_str(layers.nodes);
    svg.push_str(layers.annotations);
    svg.push_str("</svg>\n");
    svg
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
