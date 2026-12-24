//! Deterministic Draw.io `mxfile` exporter.
//!
//! Coordinates from `LayoutResult` are absolute; Draw.io requires child geometry to be
//! relative to the parent cell, so every element is emitted with `relative_x`/`relative_y`
//! resolved against its nearest container ancestor. Opaque cells and pages captured by a
//! previous import are re-inserted verbatim.

mod cells;
pub mod multipage;

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_catalog::CatalogRegistry;
use p2a_layout::LayoutResult;
use p2a_schema::projection::{DrawioCompression, ExportFidelity};
use p2a_schema::{Annotation, ArchitectureDocument, Container, Edge, Node};

use crate::error::ExportError;
use crate::report::{verify_layout_matches_document, AssetProvenance, ExportOutput};
use crate::svg::sanitize::escape_attr;
use crate::EXPORTER_VERSION;

use self::cells::{cell_id, export_cells, Builder};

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
    let annotations: BTreeMap<String, &Annotation> = page
        .topology
        .annotations
        .iter()
        .map(|a| (a.id.clone(), a))
        .collect();

    let mut b = Builder {
        registry,
        containers: &containers,
        nodes: &nodes,
        edges: &edges,
        annotations: &annotations,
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

/// Re-exported so callers can assert Draw.io export compression explicitly (E3).
pub const DRAWIO_EXPORT_COMPRESSION: DrawioCompression = DrawioCompression::PlainXml;
