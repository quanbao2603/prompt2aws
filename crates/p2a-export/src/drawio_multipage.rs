//! Multi-page Draw.io `mxfile` exporter (`WLP-4`).
//!
//! Combines per-page `<diagram>` blocks produced by [`export_drawio`] into a single
//! `<mxfile host="app.diagrams.net">` XML document with document-wide provenance (`page_id = "*"`).
//! Pure & 100% `wasm32-unknown-unknown` clean (zero filesystem, ZIP, or OS dependencies).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use p2a_catalog::CatalogRegistry;
use p2a_layout::LayoutResult;
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};

use crate::drawio_export::{export_drawio, DrawioExportOptions};
use crate::error::ExportError;
use crate::report::{AssetProvenance, ExportOutput, ExportWarning};
use crate::EXPORTER_VERSION;

fn extract_diagram_block(xml: &str) -> Result<&str, ExportError> {
    let start = xml
        .find("<diagram ")
        .ok_or_else(|| ExportError::XmlMalformed {
            reason: "single-page drawio output missing <diagram> opening tag".to_string(),
        })?;
    let end_tag = "</diagram>";
    let end = xml
        .rfind(end_tag)
        .ok_or_else(|| ExportError::XmlMalformed {
            reason: "single-page drawio output missing </diagram> closing tag".to_string(),
        })?;
    if end < start {
        return Err(ExportError::XmlMalformed {
            reason: "malformed <diagram> tag ordering in drawio output".to_string(),
        });
    }
    Ok(&xml[start..end + end_tag.len()])
}

/// Exports all pages of `doc` as a single multi-page Draw.io `mxfile` XML document.
///
/// Requires `doc.pages.len() >= 1` and `layouts.len() == doc.pages.len()` with matching
/// page IDs. Emits `<mxfile host="app.diagrams.net" ...>` containing one `<diagram>` per page.
pub fn export_drawio_multipage(
    doc: &ArchitectureDocument,
    layouts: &[LayoutResult],
    registry: &CatalogRegistry,
    options: &DrawioExportOptions,
) -> Result<ExportOutput, ExportError> {
    if doc.pages.is_empty() {
        return Err(ExportError::InvalidInput {
            reason: "document must contain at least one page for multi-page Draw.io export"
                .to_string(),
        });
    }
    if layouts.len() != doc.pages.len() {
        return Err(ExportError::InvalidInput {
            reason: format!(
                "multi-page Draw.io export requires one layout per page (expected {}, got {})",
                doc.pages.len(),
                layouts.len()
            ),
        });
    }

    let mut layout_by_page = BTreeMap::new();
    for layout in layouts {
        if layout_by_page
            .insert(layout.page_id.as_str(), layout)
            .is_some()
        {
            return Err(ExportError::InvalidInput {
                reason: format!("duplicate layout provided for page '{}'", layout.page_id),
            });
        }
    }

    let topology_fingerprint =
        fingerprint_topology(doc).map_err(|err| ExportError::InvalidInput {
            reason: format!("failed to compute document topology fingerprint: {err}"),
        })?;
    let full_fingerprint = fingerprint_full(doc).map_err(|err| ExportError::InvalidInput {
        reason: format!("failed to compute document full fingerprint: {err}"),
    })?;

    let mut xml = String::new();
    let _ = writeln!(
        xml,
        "<mxfile host=\"app.diagrams.net\" version=\"1\" exporter=\"{EXPORTER_VERSION}\">"
    );

    let mut warnings: Vec<ExportWarning> = Vec::new();
    let mut fidelity = ExportFidelity::Lossless;
    let mut layout_version = 0_u32;
    let mut options_hash = String::new();

    for (idx, page) in doc.pages.iter().enumerate() {
        let layout =
            layout_by_page
                .get(page.id.as_str())
                .ok_or_else(|| ExportError::InvalidInput {
                    reason: format!("missing layout for page '{}'", page.id),
                })?;
        if idx == 0 {
            layout_version = layout.layout_version;
            options_hash = layout.options_hash.clone();
        }
        let diagram_name = if page.name.trim().is_empty() {
            page.id.clone()
        } else {
            page.name.clone()
        };
        let page_opts = DrawioExportOptions {
            diagram_name,
            embed_opaque_cells: options.embed_opaque_cells,
        };
        let single = export_drawio(doc, layout, registry, &page_opts)?;
        if single.fidelity == ExportFidelity::OpaquePreserved {
            fidelity = ExportFidelity::OpaquePreserved;
        }
        warnings.extend(single.warnings.iter().cloned());
        let page_xml = single.as_str().map_err(|err| ExportError::XmlMalformed {
            reason: format!("drawio output is not valid UTF-8: {err}"),
        })?;
        let diagram_block = extract_diagram_block(page_xml)?;
        xml.push_str("  ");
        xml.push_str(diagram_block);
        xml.push('\n');
    }

    xml.push_str("</mxfile>\n");

    Ok(ExportOutput {
        format: "drawio_multipage".to_string(),
        mime_type: "application/vnd.jgraph.mxfile".to_string(),
        bytes: xml.into_bytes(),
        fidelity,
        provenance: AssetProvenance {
            exporter_version: EXPORTER_VERSION.to_string(),
            document_id: doc.meta.id.clone(),
            document_revision: doc.document_revision,
            page_id: "*".to_string(),
            topology_fingerprint,
            full_fingerprint,
            layout_version,
            options_hash,
            catalog_content_hash: Some(registry.catalog().content_hash.clone()),
            asset_mode: "drawio-plain-xml".to_string(),
            icons_embedded: 0,
            icons_fallback: 0,
        },
        warnings,
    })
}
