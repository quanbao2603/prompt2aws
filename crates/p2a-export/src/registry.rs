//! Open/Closed diagram exporter trait and format registry (`S3-3`).

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_layout::LayoutResult;
use p2a_schema::ArchitectureDocument;

use crate::drawio_export::DrawioExportOptions;
use crate::error::ExportError;
#[cfg(feature = "png")]
use crate::exporters::PngDiagramExporter;
use crate::exporters::{
    DrawioDiagramExporter, DrawioMultipageDiagramExporter, JsonDiagramExporter,
    MermaidDiagramExporter, SvgDiagramExporter, YamlDiagramExporter,
};
use crate::mermaid::MermaidExportOptions;
#[cfg(feature = "png")]
use crate::png::PngExportOptions;
use crate::report::ExportOutput;
use crate::svg::SvgExportOptions;
use crate::IconAssetProvider;

/// Canonical export format identifiers handled by [`ExportRegistry`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExportFormatId {
    Svg,
    Drawio,
    DrawioMultipage,
    Mermaid,
    Json,
    Yaml,
    Png,
    Custom(String),
}

impl ExportFormatId {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Svg => "svg",
            Self::Drawio => "drawio",
            Self::DrawioMultipage => "drawio_multipage",
            Self::Mermaid => "mermaid",
            Self::Json => "json",
            Self::Yaml => "yaml",
            Self::Png => "png",
            Self::Custom(name) => name.as_str(),
        }
    }
}

/// Shared export inputs passed into [`DiagramExporter::export`].
#[non_exhaustive]
pub struct ExportContext<'a> {
    pub doc: &'a ArchitectureDocument,
    pub layout: Option<&'a LayoutResult>,
    pub layouts: &'a [LayoutResult],
    pub registry: &'a CatalogRegistry,
    pub assets: &'a dyn IconAssetProvider,
    pub svg: SvgExportOptions,
    pub drawio: DrawioExportOptions,
    pub mermaid: MermaidExportOptions,
    #[cfg(feature = "png")]
    pub png: PngExportOptions,
}

impl std::fmt::Debug for ExportContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportContext")
            .field("document_id", &self.doc.meta.id)
            .field("has_layout", &self.layout.is_some())
            .field("layouts_len", &self.layouts.len())
            .field("svg", &self.svg)
            .field("drawio", &self.drawio)
            .field("mermaid", &self.mermaid)
            .finish()
    }
}

impl<'a> ExportContext<'a> {
    pub fn new(
        doc: &'a ArchitectureDocument,
        registry: &'a CatalogRegistry,
        assets: &'a dyn IconAssetProvider,
    ) -> Self {
        Self {
            doc,
            layout: None,
            layouts: &[],
            registry,
            assets,
            svg: SvgExportOptions::default(),
            drawio: DrawioExportOptions::default(),
            mermaid: MermaidExportOptions::default(),
            #[cfg(feature = "png")]
            png: PngExportOptions::default(),
        }
    }

    pub fn with_layout(mut self, layout: &'a LayoutResult) -> Self {
        self.layout = Some(layout);
        self
    }

    pub fn with_layouts(mut self, layouts: &'a [LayoutResult]) -> Self {
        self.layouts = layouts;
        self
    }

    pub fn with_svg_options(mut self, svg: SvgExportOptions) -> Self {
        self.svg = svg;
        self
    }

    pub fn with_drawio_options(mut self, drawio: DrawioExportOptions) -> Self {
        self.drawio = drawio;
        self
    }

    pub fn with_mermaid_options(mut self, mermaid: MermaidExportOptions) -> Self {
        self.mermaid = mermaid;
        self
    }

    #[cfg(feature = "png")]
    pub fn with_png_options(mut self, png: PngExportOptions) -> Self {
        self.png = png;
        self
    }

    pub(crate) fn require_layout(
        &self,
        format: &'static str,
    ) -> Result<&'a LayoutResult, ExportError> {
        self.layout.ok_or_else(|| ExportError::InvalidInput {
            reason: format!("'{format}' export requires a LayoutResult"),
        })
    }
}

/// Open/Closed trait for diagram export backends (`S3-3`).
///
/// New export formats are registered via [`ExportRegistry::register`] without modifying core
/// dispatch match statements.
pub trait DiagramExporter: Send + Sync {
    fn format_id(&self) -> ExportFormatId;
    fn format_name(&self) -> &str;
    fn mime_type(&self) -> &str;
    fn is_lossless(&self) -> bool {
        false
    }
    fn supports_multipage(&self) -> bool {
        false
    }
    fn export(&self, ctx: &ExportContext<'_>) -> Result<ExportOutput, ExportError>;
}

/// Extensible Open/Closed registry of [`DiagramExporter`] implementations.
pub struct ExportRegistry {
    exporters: BTreeMap<ExportFormatId, Box<dyn DiagramExporter>>,
}

impl std::fmt::Debug for ExportRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let keys: Vec<&str> = self.exporters.keys().map(ExportFormatId::as_str).collect();
        f.debug_struct("ExportRegistry")
            .field("formats", &keys)
            .finish()
    }
}

impl Default for ExportRegistry {
    fn default() -> Self {
        Self::default_built_in()
    }
}

impl ExportRegistry {
    /// Creates an empty exporter registry.
    pub fn new() -> Self {
        Self {
            exporters: BTreeMap::new(),
        }
    }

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
        let reg = reg.with_exporter(PngDiagramExporter);
        reg
    }

    /// Registers or overrides an exporter implementation for its [`ExportFormatId`].
    pub fn register(&mut self, exporter: impl DiagramExporter + 'static) {
        self.exporters
            .insert(exporter.format_id(), Box::new(exporter));
    }

    /// Builder-style helper to register an exporter and return `self`.
    pub fn with_exporter(mut self, exporter: impl DiagramExporter + 'static) -> Self {
        self.register(exporter);
        self
    }

    /// Returns the registered exporter for `format`, if any.
    pub fn get(&self, format: &ExportFormatId) -> Option<&dyn DiagramExporter> {
        self.exporters.get(format).map(Box::as_ref)
    }

    /// Lists all registered [`ExportFormatId`]s in deterministic sorted order.
    pub fn supported_formats(&self) -> Vec<ExportFormatId> {
        self.exporters.keys().cloned().collect()
    }

    /// Dispatches an export request to the registered exporter for `format`.
    pub fn export(
        &self,
        format: &ExportFormatId,
        ctx: &ExportContext<'_>,
    ) -> Result<ExportOutput, ExportError> {
        if let Some(exporter) = self.exporters.get(format) {
            return exporter.export(ctx);
        }
        if matches!(format, ExportFormatId::Png) {
            return Err(ExportError::PngFeatureDisabled);
        }
        Err(ExportError::UnsupportedFormat {
            format: leak_or_static_format_label(format),
        })
    }
}

fn leak_or_static_format_label(format: &ExportFormatId) -> &'static str {
    match format {
        ExportFormatId::Svg => "svg",
        ExportFormatId::Drawio => "drawio",
        ExportFormatId::DrawioMultipage => "drawio_multipage",
        ExportFormatId::Mermaid => "mermaid",
        ExportFormatId::Json => "json",
        ExportFormatId::Yaml => "yaml",
        ExportFormatId::Png => "png",
        ExportFormatId::Custom(_) => "custom",
    }
}
