//! Concrete built-in [`DiagramExporter`] implementations (`S3-3`).

use p2a_catalog::CatalogRegistry;
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{
    fingerprint_full, fingerprint_topology, to_canonical_json, to_canonical_yaml,
    ArchitectureDocument,
};

use crate::drawio_export::export_drawio;
use crate::drawio_export::multipage::export_drawio_multipage;
use crate::error::ExportError;
use crate::mermaid::export_mermaid;
#[cfg(feature = "png")]
use crate::pdf::{export_pdf_multipage, export_pdf_output};
#[cfg(feature = "png")]
use crate::png::export_png_output;
use crate::registry::{DiagramExporter, ExportContext, ExportFormatId, ExportRegistry};
use crate::report::{AssetProvenance, ExportOutput};
use crate::svg::export_svg;
use crate::EXPORTER_VERSION;

impl Default for ExportRegistry {
    fn default() -> Self {
        Self::default_built_in()
    }
}

impl ExportRegistry {
    /// Creates the default registry pre-populated with all built-in exporters (`svg`, `drawio`,
    /// `drawio_multipage`, `mermaid`, `json`, `yaml`, and `png` when the `png` feature is enabled).
    pub fn default_built_in() -> Self {
        let reg = Self::new()
            .with_exporter(SvgDiagramExporter)
            .with_exporter(DrawioDiagramExporter)
            .with_exporter(DrawioMultipageDiagramExporter)
            .with_exporter(MermaidDiagramExporter)
            .with_exporter(JsonDiagramExporter)
            .with_exporter(YamlDiagramExporter);
        #[cfg(feature = "png")]
        let reg = reg
            .with_exporter(PngDiagramExporter)
            .with_exporter(PdfDiagramExporter)
            .with_exporter(PdfMultipageDiagramExporter);
        reg
    }
}

fn document_provenance(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
) -> Result<AssetProvenance, ExportError> {
    let topo_fp = fingerprint_topology(doc).map_err(|err| ExportError::InvalidInput {
        reason: format!("failed to compute topology fingerprint: {err}"),
    })?;
    let full_fp = fingerprint_full(doc).map_err(|err| ExportError::InvalidInput {
        reason: format!("failed to compute full fingerprint: {err}"),
    })?;
    let page_id = doc.pages.first().map(|p| p.id.clone()).unwrap_or_default();
    Ok(AssetProvenance {
        exporter_version: EXPORTER_VERSION.to_string(),
        document_id: doc.meta.id.clone(),
        document_revision: doc.document_revision,
        page_id,
        topology_fingerprint: topo_fp,
        full_fingerprint: full_fp,
        layout_version: 0,
        options_hash: "canonical".to_string(),
        catalog_content_hash: Some(registry.catalog().content_hash.clone()),
        asset_mode: registry.asset_mode().as_str().to_string(),
        icons_embedded: 0,
        icons_fallback: 0,
    })
}

/// Built-in pure SVG exporter (`svg`).
#[derive(Debug, Default, Clone, Copy)]
pub struct SvgDiagramExporter;

impl DiagramExporter for SvgDiagramExporter {
    fn format_id(&self) -> ExportFormatId {
        ExportFormatId::Svg
    }
    fn format_name(&self) -> &str {
        "svg"
    }
    fn mime_type(&self) -> &str {
        "image/svg+xml"
    }
    fn export(&self, ctx: &ExportContext<'_>) -> Result<ExportOutput, ExportError> {
        let layout = ctx.require_layout("svg")?;
        export_svg(ctx.doc, layout, ctx.registry, ctx.assets, &ctx.svg)
    }
}

/// Built-in single-page Draw.io `mxfile` exporter (`drawio`).
#[derive(Debug, Default, Clone, Copy)]
pub struct DrawioDiagramExporter;

impl DiagramExporter for DrawioDiagramExporter {
    fn format_id(&self) -> ExportFormatId {
        ExportFormatId::Drawio
    }
    fn format_name(&self) -> &str {
        "drawio"
    }
    fn mime_type(&self) -> &str {
        "application/vnd.jgraph.mxfile"
    }
    fn export(&self, ctx: &ExportContext<'_>) -> Result<ExportOutput, ExportError> {
        let layout = ctx.require_layout("drawio")?;
        export_drawio(ctx.doc, layout, ctx.registry, &ctx.drawio)
    }
}

/// Built-in multi-page Draw.io `mxfile` exporter (`drawio_multipage`).
#[derive(Debug, Default, Clone, Copy)]
pub struct DrawioMultipageDiagramExporter;

impl DiagramExporter for DrawioMultipageDiagramExporter {
    fn format_id(&self) -> ExportFormatId {
        ExportFormatId::DrawioMultipage
    }
    fn format_name(&self) -> &str {
        "drawio_multipage"
    }
    fn mime_type(&self) -> &str {
        "application/vnd.jgraph.mxfile"
    }
    fn supports_multipage(&self) -> bool {
        true
    }
    fn export(&self, ctx: &ExportContext<'_>) -> Result<ExportOutput, ExportError> {
        export_drawio_multipage(ctx.doc, ctx.layouts, ctx.registry, &ctx.drawio)
    }
}

/// Built-in Mermaid flowchart exporter (`mermaid`).
#[derive(Debug, Default, Clone, Copy)]
pub struct MermaidDiagramExporter;

impl DiagramExporter for MermaidDiagramExporter {
    fn format_id(&self) -> ExportFormatId {
        ExportFormatId::Mermaid
    }
    fn format_name(&self) -> &str {
        "mermaid"
    }
    fn mime_type(&self) -> &str {
        "text/vnd.mermaid"
    }
    fn export(&self, ctx: &ExportContext<'_>) -> Result<ExportOutput, ExportError> {
        let layout = ctx.require_layout("mermaid")?;
        export_mermaid(ctx.doc, layout, &ctx.mermaid)
    }
}

/// Built-in lossless canonical JSON exporter (`json`).
#[derive(Debug, Default, Clone, Copy)]
pub struct JsonDiagramExporter;

impl DiagramExporter for JsonDiagramExporter {
    fn format_id(&self) -> ExportFormatId {
        ExportFormatId::Json
    }
    fn format_name(&self) -> &str {
        "json"
    }
    fn mime_type(&self) -> &str {
        "application/json"
    }
    fn is_lossless(&self) -> bool {
        true
    }
    fn supports_multipage(&self) -> bool {
        true
    }
    fn export(&self, ctx: &ExportContext<'_>) -> Result<ExportOutput, ExportError> {
        let json = to_canonical_json(ctx.doc).map_err(|err| ExportError::InvalidInput {
            reason: format!("canonical JSON serialization failed: {err}"),
        })?;
        Ok(ExportOutput {
            format: "json".to_string(),
            mime_type: "application/json".to_string(),
            bytes: json.into_bytes(),
            fidelity: ExportFidelity::Lossless,
            provenance: document_provenance(ctx.doc, ctx.registry)?,
            warnings: Vec::new(),
        })
    }
}

/// Built-in lossless canonical YAML exporter (`yaml`).
#[derive(Debug, Default, Clone, Copy)]
pub struct YamlDiagramExporter;

impl DiagramExporter for YamlDiagramExporter {
    fn format_id(&self) -> ExportFormatId {
        ExportFormatId::Yaml
    }
    fn format_name(&self) -> &str {
        "yaml"
    }
    fn mime_type(&self) -> &str {
        "application/yaml"
    }
    fn is_lossless(&self) -> bool {
        true
    }
    fn supports_multipage(&self) -> bool {
        true
    }
    fn export(&self, ctx: &ExportContext<'_>) -> Result<ExportOutput, ExportError> {
        let yaml = to_canonical_yaml(ctx.doc).map_err(|err| ExportError::InvalidInput {
            reason: format!("canonical YAML serialization failed: {err}"),
        })?;
        Ok(ExportOutput {
            format: "yaml".to_string(),
            mime_type: "application/yaml".to_string(),
            bytes: yaml.into_bytes(),
            fidelity: ExportFidelity::Lossless,
            provenance: document_provenance(ctx.doc, ctx.registry)?,
            warnings: Vec::new(),
        })
    }
}

/// Built-in deterministic PNG rasterizer exporter (`png`, enabled with `--features png`).
#[cfg(feature = "png")]
#[derive(Debug, Default, Clone, Copy)]
pub struct PngDiagramExporter;

#[cfg(feature = "png")]
impl DiagramExporter for PngDiagramExporter {
    fn format_id(&self) -> ExportFormatId {
        ExportFormatId::Png
    }
    fn format_name(&self) -> &str {
        "png"
    }
    fn mime_type(&self) -> &str {
        "image/png"
    }
    fn export(&self, ctx: &ExportContext<'_>) -> Result<ExportOutput, ExportError> {
        let layout = ctx.require_layout("png")?;
        export_png_output(
            ctx.doc,
            layout,
            ctx.registry,
            ctx.assets,
            &ctx.svg,
            &ctx.png,
        )
    }
}

/// Built-in single-page deterministic PDF 1.4 exporter (`pdf`, enabled with `--features png`).
#[cfg(feature = "png")]
#[derive(Debug, Default, Clone, Copy)]
pub struct PdfDiagramExporter;

#[cfg(feature = "png")]
impl DiagramExporter for PdfDiagramExporter {
    fn format_id(&self) -> ExportFormatId {
        ExportFormatId::Pdf
    }
    fn format_name(&self) -> &str {
        "pdf"
    }
    fn mime_type(&self) -> &str {
        "application/pdf"
    }
    fn export(&self, ctx: &ExportContext<'_>) -> Result<ExportOutput, ExportError> {
        let layout = ctx.require_layout("pdf")?;
        export_pdf_output(
            ctx.doc,
            layout,
            ctx.registry,
            ctx.assets,
            &ctx.svg,
            &ctx.png,
        )
    }
}

/// Built-in multi-page deterministic PDF 1.4 exporter (`pdf_multipage`, enabled with `--features png`).
#[cfg(feature = "png")]
#[derive(Debug, Default, Clone, Copy)]
pub struct PdfMultipageDiagramExporter;

#[cfg(feature = "png")]
impl DiagramExporter for PdfMultipageDiagramExporter {
    fn format_id(&self) -> ExportFormatId {
        ExportFormatId::PdfMultipage
    }
    fn format_name(&self) -> &str {
        "pdf_multipage"
    }
    fn mime_type(&self) -> &str {
        "application/pdf"
    }
    fn supports_multipage(&self) -> bool {
        true
    }
    fn export(&self, ctx: &ExportContext<'_>) -> Result<ExportOutput, ExportError> {
        export_pdf_multipage(
            ctx.doc,
            ctx.layouts,
            ctx.registry,
            ctx.assets,
            &ctx.svg,
            &ctx.png,
        )
    }
}
