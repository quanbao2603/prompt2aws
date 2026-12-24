//! Unified single-page and document export orchestration (`S2-3`).

use std::sync::Arc;

use p2a_catalog::CatalogRegistry;
#[cfg(not(feature = "png"))]
use p2a_export::ExportError;
use p2a_export::{
    export_drawio, export_mermaid, export_svg, DrawioExportOptions, ExportOutput,
    IconAssetProvider, MermaidExportOptions, SvgExportOptions,
};
use p2a_layout::{ApproxTextMeasurer, LayoutOptions, LayoutResult, TextMeasurer};
use p2a_ports::CancellationCheck;
use p2a_schema::{ArchitectureDocument, ValidationReport};
use p2a_validator::ValidatorOptions;
use serde::{Deserialize, Serialize};

use super::document_export::{
    run_document_export, validate_document_export_scale, DocumentExportRequest,
    DocumentExportResult,
};
use super::layout_cache::LruLayoutCache;
use super::layout_service::{validate_and_layout_page, ValidateAndLayoutPageRequest};
use super::preview::{run_png_preview_export, PngPreviewRequest, PngPreviewResult};
use crate::ApplicationError;

/// Output format requested from the `ExportArchitecture` use case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Svg,
    Png,
    Pdf,
    Drawio,
    Mermaid,
}

impl ExportFormat {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Pdf => "pdf",
            Self::Drawio => "drawio",
            Self::Mermaid => "mermaid",
        }
    }
}

/// Request DTO for the `ExportArchitecture` use case.
#[derive(Debug, Clone)]
pub struct ExportArchitectureRequest {
    pub format: ExportFormat,
    /// Page to export; when `None` the first page in canonical order is used.
    pub page_id: Option<String>,
    pub validator_options: ValidatorOptions,
    pub layout_options: LayoutOptions,
    pub theme: p2a_schema::layout::ThemePreset,
    pub edge_routing: p2a_schema::layout::EdgeRoutingStyle,
    /// PNG raster scale in `[1.0, 4.0]` (ignored for non-PNG formats).
    pub png_scale: f32,
}

impl Default for ExportArchitectureRequest {
    fn default() -> Self {
        Self {
            format: ExportFormat::Svg,
            page_id: None,
            validator_options: ValidatorOptions::default(),
            layout_options: LayoutOptions::default(),
            theme: p2a_schema::layout::ThemePreset::AwsOfficial,
            edge_routing: p2a_schema::layout::EdgeRoutingStyle::Orthogonal,
            png_scale: 1.0,
        }
    }
}

/// Successful export plus the layout and validation used to produce it.
#[derive(Debug, Clone)]
pub struct ExportArchitectureResult {
    pub output: ExportOutput,
    pub layout: LayoutResult,
    pub validation: ValidationReport,
}

/// Application service coordinating validation, cached/fresh layout, and diagram export.
#[derive(Debug)]
pub struct ExportArchitectureService<'a> {
    catalog: &'a CatalogRegistry,
    cache: Option<Arc<LruLayoutCache>>,
}

impl<'a> ExportArchitectureService<'a> {
    /// Constructs a stateless `ExportArchitectureService` without a shared layout cache.
    pub fn new(catalog: &'a CatalogRegistry) -> Self {
        Self {
            catalog,
            cache: None,
        }
    }

    /// Constructs an `ExportArchitectureService` sharing the container-injected [`LruLayoutCache`].
    pub fn with_cache(catalog: &'a CatalogRegistry, cache: Arc<LruLayoutCache>) -> Self {
        Self {
            catalog,
            cache: Some(cache),
        }
    }

    /// Executes `ExportArchitecture`: validate -> layout -> export (blocks on errors).
    pub fn export(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        assets: &dyn IconAssetProvider,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        self.export_with(doc, request, assets, &ApproxTextMeasurer, &|| false)
    }

    /// Unified cancellation variant accepting `&dyn CancellationCheck` (`P2-2`).
    pub fn export_cancellable(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        assets: &dyn IconAssetProvider,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        self.export_with_cancellable(doc, request, assets, &ApproxTextMeasurer, cancel)
    }

    /// Variant accepting custom `TextMeasurer` and `&dyn CancellationCheck`.
    pub fn export_with_cancellable(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        assets: &dyn IconAssetProvider,
        measurer: &dyn TextMeasurer,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        self.export_with(doc, request, assets, measurer, &|| cancel.is_cancelled())
    }

    /// Unified export pipeline handling `Svg`, `Png`, `Drawio`, and `Mermaid`.
    pub fn export_with(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        assets: &dyn IconAssetProvider,
        measurer: &dyn TextMeasurer,
        should_cancel: &dyn Fn() -> bool,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        let (validation, layout) = validate_and_layout_page(ValidateAndLayoutPageRequest {
            catalog: self.catalog,
            cache: self.cache.as_deref(),
            doc,
            page_id: request.page_id.as_deref(),
            validator_options: request.validator_options,
            layout_options: &request.layout_options,
            measurer,
            should_cancel,
        })?;
        let svg_opts = |include_trace_attributes| SvgExportOptions {
            theme: request.theme,
            edge_routing: request.edge_routing,
            include_trace_attributes,
        };
        let output = match request.format {
            ExportFormat::Svg => export_svg(doc, &layout, self.catalog, assets, &svg_opts(true))?,
            ExportFormat::Drawio => {
                export_drawio(doc, &layout, self.catalog, &DrawioExportOptions::default())?
            }
            ExportFormat::Mermaid => {
                export_mermaid(doc, &layout, &MermaidExportOptions::default())?
            }
            #[cfg(feature = "png")]
            ExportFormat::Png => p2a_export::export_png_output(
                doc,
                &layout,
                self.catalog,
                assets,
                &svg_opts(false),
                &p2a_export::PngExportOptions {
                    scale: request.png_scale,
                    ..Default::default()
                },
            )?,
            #[cfg(not(feature = "png"))]
            ExportFormat::Png => {
                return Err(ApplicationError::Export(ExportError::PngFeatureDisabled))
            }
            #[cfg(feature = "png")]
            ExportFormat::Pdf => p2a_export::export_pdf_output(
                doc,
                &layout,
                self.catalog,
                assets,
                &svg_opts(false),
                &p2a_export::PngExportOptions {
                    scale: request.png_scale,
                    ..Default::default()
                },
            )?,
            #[cfg(not(feature = "png"))]
            ExportFormat::Pdf => {
                return Err(ApplicationError::Export(ExportError::PngFeatureDisabled))
            }
        };
        Ok(ExportArchitectureResult {
            output,
            layout,
            validation,
        })
    }

    /// Exports one page as a bounded preview PNG (`scale` in `[0.5, 2.0]`).
    pub fn export_png_preview_cancellable(
        &self,
        doc: &ArchitectureDocument,
        request: &PngPreviewRequest,
        assets: &dyn IconAssetProvider,
        cancel: &dyn CancellationCheck,
    ) -> Result<PngPreviewResult, ApplicationError> {
        run_png_preview_export(
            self.catalog,
            self.cache.as_deref(),
            doc,
            request,
            assets,
            cancel,
        )
    }

    /// Exports `doc` while rejecting non-PNG exports with explicit `scale != 1.0`.
    pub fn export_with_explicit_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        explicit_scale: Option<f32>,
        assets: &dyn IconAssetProvider,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        let Some(scale) = explicit_scale else {
            return self.export_cancellable(doc, request, assets, cancel);
        };
        if request.format != ExportFormat::Png && request.format != ExportFormat::Pdf {
            validate_document_export_scale(scale)?;
        }
        let mut scaled = request.clone();
        scaled.png_scale = scale;
        self.export_cancellable(doc, &scaled, assets, cancel)
    }

    /// Exports a whole document in canonical YAML/JSON, multi-page Draw.io, or multi-page PDF format.
    pub fn export_document(
        &self,
        doc: &ArchitectureDocument,
        req: &DocumentExportRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        run_document_export(self.catalog, doc, req, &p2a_export::NoIconAssets, cancel)
    }

    /// Exports a whole document with explicit live assets (used by `RenderExportFacade` to embed real icons).
    pub fn export_document_with_assets(
        &self,
        doc: &ArchitectureDocument,
        req: &DocumentExportRequest,
        assets: &dyn IconAssetProvider,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        run_document_export(self.catalog, doc, req, assets, cancel)
    }

    /// Exports a whole document while enforcing the shared non-vector `scale == 1.0` guard
    /// (`SPEC.md §3.7`) or `1.0..=4.0` raster scale for `pdf_multipage`, using live icon assets.
    pub fn export_document_with_scale_and_assets(
        &self,
        doc: &ArchitectureDocument,
        req: &DocumentExportRequest,
        scale: f32,
        assets: &dyn IconAssetProvider,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        if req.format == crate::render_export::CanonicalExportFormat::PdfMultipage {
            if !scale.is_finite() || !(1.0..=4.0).contains(&scale) {
                return Err(ApplicationError::InvalidInput {
                    code: "UNSUPPORTED_OPTION",
                    message: "pdf_multipage scale factor must be finite and within 1.0..=4.0"
                        .to_string(),
                });
            }
            let mut scaled = req.clone();
            scaled.scale = scale;
            return run_document_export(self.catalog, doc, &scaled, assets, cancel);
        }
        validate_document_export_scale(scale)?;
        run_document_export(self.catalog, doc, req, assets, cancel)
    }

    /// Exports a whole document while enforcing the shared non-vector `scale == 1.0` guard (`SPEC.md §3.7`).
    pub fn export_document_with_scale(
        &self,
        doc: &ArchitectureDocument,
        req: &DocumentExportRequest,
        scale: f32,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        self.export_document_with_scale_and_assets(
            doc,
            req,
            scale,
            &p2a_export::NoIconAssets,
            cancel,
        )
    }
}
