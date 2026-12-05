//! Deterministic Draw.io `mxfile` exporter.
//!
//! Coordinates from `LayoutResult` are absolute; Draw.io requires child geometry to be
//! relative to the parent cell, so every element is emitted with `relative_x`/`relative_y`
//! resolved against its nearest container ancestor. Opaque cells and pages captured by a
//! previous import are re-inserted verbatim.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_catalog::CatalogRegistry;
use p2a_layout::LayoutResult;
use p2a_schema::projection::{DrawioCompression, DrawioProjection, ExportFidelity};
use p2a_schema::{ArchitectureDocument, Container, Edge, Node};

use crate::error::ExportError;
use crate::report::{verify_layout_matches_document, AssetProvenance, ExportOutput, ExportWarning};
use crate::svg_sanitize::escape_attr;
use crate::EXPORTER_VERSION;

/// Options for Draw.io export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawioExportOptions {
    /// Diagram name written into the `<diagram>` element.
    pub diagram_name: String,
    /// Emit `plain_xml` (deterministic, diff-friendly). Compressed output is import-only (E3).
    pub embed_opaque_cells: bool,
}

impl Default for DrawioExportOptions {
    fn default() -> Self {
        Self {
            diagram_name: "prompt2aws".to_string(),
            embed_opaque_cells: true,
        }
    }
}

/// Accumulator for one page's Draw.io cells.
struct Builder<'a> {
    registry: &'a CatalogRegistry,
    containers: &'a BTreeMap<String, &'a Container>,
    nodes: &'a BTreeMap<String, &'a Node>,
    edges: &'a BTreeMap<String, &'a Edge>,
    cells: String,
    warnings: Vec<ExportWarning>,
}

impl Builder<'_> {
    /// Resolves the Draw.io parent cell id for an element (page root = `"1"`).
    fn parent_cell(&self, parent: Option<&str>) -> String {
        match parent {
            Some(pid) if self.containers.contains_key(pid) => cell_id(pid),
            _ => "1".to_string(),
        }
    }

    /// Absolute origin of a parent cell, used to convert to relative geometry.
    fn parent_origin(&self, parent: Option<&str>, layout: &LayoutResult) -> (i32, i32) {
        match parent {
            Some(pid) => layout
                .containers
                .get(pid)
                .map(|c| (c.outer_rect.x, c.outer_rect.y))
                .unwrap_or((0, 0)),
            None => (0, 0),
        }
    }
}

/// Deterministic stable Draw.io cell id for a canonical element id.
fn cell_id(id: &str) -> String {
    let mut out = String::with_capacity(id.len() + 2);
    out.push_str("c-");
    for ch in id.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out
}

struct VertexCell<'a> {
    id: &'a str,
    parent: &'a str,
    value: &'a str,
    style: &'a str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

/// Writes an `mxCell` vertex with relative geometry.
fn write_vertex(out: &mut String, cell: &VertexCell<'_>) {
    let _ = writeln!(
        out,
        "        <mxCell id=\"{}\" value=\"{}\" style=\"{}\" vertex=\"1\" parent=\"{}\">",
        escape_attr(cell.id),
        escape_attr(cell.value),
        escape_attr(cell.style),
        escape_attr(cell.parent)
    );
    let _ = writeln!(
        out,
        "          <mxGeometry x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" as=\"geometry\"/>",
        cell.x,
        cell.y,
        cell.w.max(1),
        cell.h.max(1)
    );
    out.push_str("        </mxCell>\n");
}

/// Draw.io style for a container kind (group frames mirror AWS icon shapes).
fn container_style(kind: &p2a_schema::ContainerKind, dashed: bool) -> String {
    let base = match kind {
        p2a_schema::ContainerKind::AwsCloud => "rounded=0;fillColor=none;strokeColor=#232F3E;",
        p2a_schema::ContainerKind::AwsAccount => "rounded=0;fillColor=none;strokeColor=#232F3E;",
        p2a_schema::ContainerKind::Region => "rounded=0;fillColor=none;strokeColor=#00A4A6;",
        p2a_schema::ContainerKind::Vpc => "rounded=0;fillColor=none;strokeColor=#8C4FFF;",
        p2a_schema::ContainerKind::AvailabilityZone => {
            "rounded=0;fillColor=none;strokeColor=#147EBA;"
        }
        p2a_schema::ContainerKind::PublicSubnet => "rounded=0;fillColor=none;strokeColor=#7AA116;",
        p2a_schema::ContainerKind::PrivateSubnet => "rounded=0;fillColor=none;strokeColor=#00A4A6;",
        p2a_schema::ContainerKind::SecurityGroup => "rounded=0;fillColor=none;strokeColor=#DD344C;",
        p2a_schema::ContainerKind::AutoScalingGroup => {
            "rounded=0;fillColor=none;strokeColor=#ED7100;"
        }
        p2a_schema::ContainerKind::OnPremises | p2a_schema::ContainerKind::ExternalZone => {
            "rounded=0;fillColor=none;strokeColor=#7D8998;"
        }
        _ => "rounded=0;fillColor=none;strokeColor=#879196;",
    };
    let dash = if dashed {
        "dashed=1;dashPattern=6 4;"
    } else {
        ""
    };
    let kind_tag = kind.as_str();
    format!(
        "{base}{dash}container=1;collapsible=0;verticalAlign=top;align=left;spacingLeft=8;spacingTop=4;p2a_kind={kind_tag};"
    )
}

/// Draw.io style for a node, honoring `CuratedServiceRule.drawio_shape` when available.
fn node_style(registry: &CatalogRegistry, node: &Node, entry_id: &str) -> String {
    let shape = match registry.rule_for(entry_id) {
        p2a_catalog::ResolvedRule::Curated(rule) => rule.drawio_shape.clone(),
        p2a_catalog::ResolvedRule::Fallback(_) => None,
    };
    let mut meta = format!("p2a_node_kind={};", node.kind.as_str());
    if let Some(cref) = node.catalog_ref.as_ref() {
        let _ = write!(
            meta,
            "p2a_catalog_id={};p2a_entry_id={};",
            cref.catalog_id, cref.entry_id
        );
    } else if !entry_id.is_empty() {
        let _ = write!(meta, "p2a_entry_id={entry_id};");
    }
    match shape {
        Some(shape) => format!(
            "shape={shape};labelBackgroundColor=none;verticalLabelPosition=bottom;verticalAlign=top;html=0;{meta}"
        ),
        None => format!(
            "rounded=1;arcSize=10;labelBackgroundColor=none;verticalLabelPosition=bottom;verticalAlign=top;html=0;{meta}"
        ),
    }
}

/// Exports one page as Draw.io `mxfile` XML.
pub fn export_drawio(
    doc: &ArchitectureDocument,
    layout: &LayoutResult,
    registry: &CatalogRegistry,
    options: &DrawioExportOptions,
) -> Result<ExportOutput, ExportError> {
    let page = doc
        .pages
        .iter()
        .find(|p| p.id == layout.page_id)
        .ok_or_else(|| ExportError::InvalidInput {
            reason: format!("page '{}' not found in document", layout.page_id),
        })?;

    verify_layout_matches_document(doc, layout)?;

    let containers: BTreeMap<String, &Container> = page
        .topology
        .containers
        .iter()
        .map(|c| (c.id.clone(), c))
        .collect();
    let nodes: BTreeMap<String, &Node> = page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.clone(), n))
        .collect();
    let edges: BTreeMap<String, &Edge> = page
        .topology
        .edges
        .iter()
        .map(|e| (e.id.clone(), e))
        .collect();

    let mut b = Builder {
        registry,
        containers: &containers,
        nodes: &nodes,
        edges: &edges,
        cells: String::new(),
        warnings: Vec::new(),
    };

    export_cells(
        &mut b,
        layout,
        page.projections.drawio.as_ref(),
        options.embed_opaque_cells,
    );

    let projection = page.projections.drawio.as_ref();
    let opaque_cells = projection.map(|p| p.opaque_cells.len()).unwrap_or(0);
    let opaque_pages = projection.map(|p| p.opaque_pages.len()).unwrap_or(0);

    let mut xml = String::new();
    let _ = writeln!(
        xml,
        "<mxfile host=\"prompt2aws\" version=\"1\" exporter=\"{EXPORTER_VERSION}\">"
    );
    let _ = writeln!(
        xml,
        "  <diagram id=\"{}\" name=\"{}\">",
        escape_attr(&cell_id(&page.id)),
        escape_attr(&options.diagram_name)
    );
    xml.push_str(
        "    <mxGraphModel dx=\"800\" dy=\"600\" grid=\"1\" gridSize=\"8\" guides=\"1\" \
                  tooltips=\"1\" connect=\"1\" arrows=\"1\" fold=\"1\" page=\"1\" pageScale=\"1\" \
                  math=\"0\" shadow=\"0\">\n",
    );
    xml.push_str("      <root>\n");
    xml.push_str("        <mxCell id=\"0\"/>\n");
    xml.push_str("        <mxCell id=\"1\" parent=\"0\"/>\n");
    xml.push_str(&b.cells);
    xml.push_str("      </root>\n");
    xml.push_str("    </mxGraphModel>\n");
    xml.push_str("  </diagram>\n");
    xml.push_str("</mxfile>\n");

    let fidelity = if opaque_cells > 0 || opaque_pages > 0 {
        ExportFidelity::OpaquePreserved
    } else {
        ExportFidelity::Lossless
    };

    Ok(ExportOutput {
        format: "drawio".to_string(),
        mime_type: "application/vnd.jgraph.mxfile".to_string(),
        bytes: xml.into_bytes(),
        fidelity,
        provenance: AssetProvenance {
            exporter_version: EXPORTER_VERSION.to_string(),
            document_id: doc.meta.id.clone(),
            document_revision: doc.document_revision,
            page_id: layout.page_id.clone(),
            topology_fingerprint: layout.topology_fingerprint.clone(),
            full_fingerprint: layout.full_fingerprint.clone(),
            layout_version: layout.layout_version,
            options_hash: layout.options_hash.clone(),
            catalog_content_hash: Some(registry.catalog().content_hash.clone()),
            asset_mode: "drawio-plain-xml".to_string(),
            icons_embedded: 0,
            icons_fallback: 0,
        },
        warnings: b.warnings,
    })
}

/// Emits every container, node, edge, then re-inserts preserved opaque cells.
fn export_cells(
    b: &mut Builder<'_>,
    layout: &LayoutResult,
    projection: Option<&DrawioProjection>,
    embed_opaque_cells: bool,
) {
    // Containers outermost-first so parents exist before children reference them.
    let mut order: Vec<&String> = layout.containers.keys().collect();
    order.sort_by_key(|id| {
        let depth = layout
            .containers
            .get(*id)
            .map(|c| c.depth)
            .unwrap_or_default();
        (depth, (*id).clone())
    });

    for cid in order {
        let Some(cg) = layout.containers.get(cid) else {
            continue;
        };
        let Some(sem) = b.containers.get(&cg.id) else {
            continue;
        };
        let dashed = matches!(sem.border_style, Some(p2a_schema::BorderStyle::Dashed));
        let parent = b.parent_cell(cg.parent.as_deref());
        let (px, py) = b.parent_origin(cg.parent.as_deref(), layout);
        let style = container_style(&sem.kind, dashed);
        let id = cell_id(&cg.id);
        write_vertex(
            &mut b.cells,
            &VertexCell {
                id: &id,
                parent: &parent,
                value: &sem.label,
                style: &style,
                x: cg.outer_rect.x - px,
                y: cg.outer_rect.y - py,
                w: cg.outer_rect.w,
                h: cg.outer_rect.h,
            },
        );
    }

    for (nid, ng) in &layout.nodes {
        let Some(sem) = b.nodes.get(nid) else {
            continue;
        };
        let entry_id = sem
            .catalog_ref
            .as_ref()
            .map(|c| c.entry_id.clone())
            .unwrap_or_default();
        let style = node_style(b.registry, sem, &entry_id);
        let parent = b.parent_cell(ng.parent.as_deref());
        let (px, py) = b.parent_origin(ng.parent.as_deref(), layout);
        let id = cell_id(nid);
        write_vertex(
            &mut b.cells,
            &VertexCell {
                id: &id,
                parent: &parent,
                value: &sem.label,
                style: &style,
                x: ng.body_rect.x - px,
                y: ng.body_rect.y - py,
                w: ng.body_rect.w,
                h: ng.body_rect.h,
            },
        );
    }

    for (eid, route) in &layout.edges {
        let Some(sem) = b.edges.get(eid) else {
            continue;
        };
        write_edge(&mut b.cells, eid, route, sem, layout);
    }

    if embed_opaque_cells {
        if let Some(proj) = projection {
            for cell in &proj.opaque_cells {
                if cell.raw_xml.trim().is_empty() {
                    continue;
                }
                let _ = writeln!(b.cells, "        {}", cell.raw_xml.trim());
                b.warnings.push(ExportWarning::warning(
                    "OPAQUE_CELL_REEMITTED",
                    Some(cell.cell_id.clone()),
                    "preserved opaque Draw.io cell re-inserted verbatim".to_string(),
                ));
            }
            for page in &proj.opaque_pages {
                b.warnings.push(ExportWarning::warning(
                    "OPAQUE_PAGE_PRESERVED",
                    Some(page.page_id.clone()),
                    format!(
                        "opaque Draw.io page preserved but not materialized (encoding: {})",
                        page.encoding.as_deref().unwrap_or("unknown")
                    ),
                ));
            }
        }
    }
}

/// Writes an `mxCell` edge with an `<Array as="points">` waypoint list.
fn write_edge(
    out: &mut String,
    edge_id: &str,
    route: &p2a_layout::EdgeRoute,
    sem: &Edge,
    _layout: &LayoutResult,
) {
    let base = match sem.style.as_ref().map(|s| s.dashed).unwrap_or(false) {
        true => "edgeStyle=orthogonalEdgeStyle;rounded=0;dashed=1;dashPattern=6 4;html=0;",
        false => "edgeStyle=orthogonalEdgeStyle;rounded=0;html=0;",
    };
    let start_arrow = match sem.direction {
        p2a_schema::EdgeDirection::Bidirectional => "startArrow=classic;",
        _ => "startArrow=none;",
    };
    let end_arrow = match sem.direction {
        p2a_schema::EdgeDirection::OneWay | p2a_schema::EdgeDirection::Bidirectional => {
            "endArrow=classic;"
        }
        p2a_schema::EdgeDirection::None => "endArrow=none;",
    };
    let style = format!("{base}{start_arrow}{end_arrow}");

    let _ = writeln!(
        out,
        "        <mxCell id=\"{}\" value=\"{}\" style=\"{}\" edge=\"1\" parent=\"1\" source=\"{}\" target=\"{}\">",
        escape_attr(&cell_id(edge_id)),
        escape_attr(sem.label.as_deref().unwrap_or("")),
        escape_attr(&style),
        escape_attr(&cell_id(&route.effective_from)),
        escape_attr(&cell_id(&route.effective_to)),
    );

    // Interior points only: drop the endpoints that sit on port boundaries.
    let interior: Vec<_> = if route.points.len() > 2 {
        route.points[1..route.points.len() - 1].to_vec()
    } else {
        Vec::new()
    };

    if interior.is_empty() {
        out.push_str("          <mxGeometry relative=\"1\" as=\"geometry\"/>\n");
    } else {
        out.push_str("          <mxGeometry relative=\"1\" as=\"geometry\">\n");
        out.push_str("            <Array as=\"points\">\n");
        for pt in &interior {
            let _ = writeln!(
                out,
                "              <mxPoint x=\"{}\" y=\"{}\"/>",
                pt.x, pt.y
            );
        }
        out.push_str("            </Array>\n");
        out.push_str("          </mxGeometry>\n");
    }
    out.push_str("        </mxCell>\n");
}

/// Re-exported so callers can assert Draw.io export compression explicitly (E3).
pub const DRAWIO_EXPORT_COMPRESSION: DrawioCompression = DrawioCompression::PlainXml;
