//! Pure validation, layout, export, and Draw.io import use-case services.
//!
//! Zero filesystem, HTTP, CLI, or persistence dependencies (pure core).

use p2a_catalog::CatalogRegistry;
#[cfg(not(feature = "png"))]
use p2a_export::ExportError;
use p2a_export::{
    export_drawio, export_mermaid, export_svg, import_drawio, DrawioExportOptions,
    DrawioImportOptions, ExportOutput, IconAssetProvider, ImportOutput, MermaidExportOptions,
    SvgExportOptions,
};
use p2a_layout::{
    layout_document, layout_page, ApproxTextMeasurer, LayoutOptions, LayoutResult, TextMeasurer,
};
use p2a_ports::CancellationCheck;
use p2a_schema::{ArchitectureDocument, ValidationReport};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use crate::document_export::{run_document_export, validate_document_export_scale};
pub use crate::document_export::{
    CanonicalExportFormat, DocumentExportRequest, DocumentExportResult,
};
use crate::render_export_preview::run_png_preview_export;
pub use crate::render_export_preview::{PngPreviewRequest, PngPreviewResult};
use crate::ApplicationError;

/// Request DTO for the `RenderArchitecture` use case.
#[derive(Debug, Clone, Default)]
pub struct RenderArchitectureRequest {
    /// Specific page ID to lay out; if `None`, lays out all pages in canonical order.
    pub page_id: Option<String>,
    pub validator_options: ValidatorOptions,
    pub layout_options: LayoutOptions,
}

/// Output DTO of the `RenderArchitecture` use case.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderArchitectureResult {
    pub validation: ValidationReport,
    pub layouts: Vec<LayoutResult>,
}

/// Stateless application service coordinating validation and layout.
#[derive(Debug)]
pub struct LayoutService<'a> {
    catalog: &'a CatalogRegistry,
}

impl<'a> LayoutService<'a> {
    pub fn new(catalog: &'a CatalogRegistry) -> Self {
        Self { catalog }
    }

    /// Executes `RenderArchitecture`: validates `doc` via `p2a-validator` first,
    /// rejects on any blocking error, then computes deterministic layout via `p2a-layout`.
    pub fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        let measurer = ApproxTextMeasurer;
        self.render_architecture_with(doc, request, &measurer, &|| false)
    }

    /// Unified cancellation variant accepting `&dyn CancellationCheck` (`P2-2`).
    pub fn render_architecture_cancellable(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        let measurer = ApproxTextMeasurer;
        self.render_architecture_with_cancellable(doc, request, &measurer, cancel)
    }

    /// Variant accepting custom `TextMeasurer` and `&dyn CancellationCheck`.
    pub fn render_architecture_with_cancellable(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        measurer: &dyn TextMeasurer,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        self.render_architecture_with(doc, request, measurer, &|| cancel.is_cancelled())
    }

    /// Variant accepting custom `TextMeasurer` and cancellation callback.
    pub fn render_architecture_with(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        measurer: &dyn TextMeasurer,
        should_cancel: &dyn Fn() -> bool,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        let validator = ArchitectureValidator::new(self.catalog);
        let validation = validator.validate(doc, request.validator_options);
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        let layouts = match request.page_id.as_deref() {
            Some(pid) => vec![layout_page(
                doc,
                pid,
                &request.layout_options,
                measurer,
                should_cancel,
            )?],
            None => layout_document(doc, &request.layout_options, measurer, should_cancel)?,
        };

        Ok(RenderArchitectureResult {
            validation,
            layouts,
        })
    }
}

/// Output format requested from the `ExportArchitecture` use case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Svg,
    Png,
    Drawio,
    Mermaid,
}

impl ExportFormat {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Png => "png",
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

/// Stateless application service coordinating validation, layout, and export.
#[derive(Debug)]
pub struct ExportArchitectureService<'a> {
    catalog: &'a CatalogRegistry,
}

impl<'a> ExportArchitectureService<'a> {
    pub fn new(catalog: &'a CatalogRegistry) -> Self {
        Self { catalog }
    }

    /// Executes `ExportArchitecture`: validate -> layout -> export.
    ///
    /// Export is blocked whenever validation reports a blocking error, so callers
    /// cannot bypass the validator (phase-3 §1.1 item 7).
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

    /// Variant accepting a custom `TextMeasurer` and cancellation callback.
    pub fn export_with(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        assets: &dyn IconAssetProvider,
        measurer: &dyn TextMeasurer,
        should_cancel: &dyn Fn() -> bool,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        let (validation, layout) = validate_and_layout_page(
            self.catalog,
            doc,
            request.page_id.as_deref(),
            request.validator_options,
            &request.layout_options,
            measurer,
            should_cancel,
        )?;
        let output = match request.format {
            ExportFormat::Svg => export_svg(
                doc,
                &layout,
                self.catalog,
                assets,
                &SvgExportOptions {
                    theme: request.theme,
                    edge_routing: request.edge_routing,
                    include_trace_attributes: true,
                },
            )?,
            ExportFormat::Drawio => {
                export_drawio(doc, &layout, self.catalog, &DrawioExportOptions::default())?
            }
            ExportFormat::Mermaid => {
                export_mermaid(doc, &layout, &MermaidExportOptions::default())?
            }
            ExportFormat::Png => export_png_output(doc, &layout, request, assets, self.catalog)?,
        };
        Ok(ExportArchitectureResult {
            output,
            layout,
            validation,
        })
    }

    /// Exports one page as a bounded visual preview PNG (`scale` in `[0.5, 2.0]`) without
    /// weakening the `[1.0, 4.0]` contract on `export*`.
    pub fn export_png_preview_cancellable(
        &self,
        doc: &ArchitectureDocument,
        request: &PngPreviewRequest,
        assets: &dyn IconAssetProvider,
        cancel: &dyn CancellationCheck,
    ) -> Result<PngPreviewResult, ApplicationError> {
        run_png_preview_export(self.catalog, doc, request, assets, cancel)
    }

    /// Exports `doc` via `export_cancellable` while rejecting non-PNG exports with explicit
    /// `scale != 1.0` (`SPEC.md §3.7`).
    pub fn export_with_explicit_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        explicit_scale: Option<f32>,
        assets: &dyn IconAssetProvider,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        if let Some(scale) = explicit_scale {
            if request.format != ExportFormat::Png {
                crate::document_export::validate_document_export_scale(scale)?;
            }
            let mut scaled = request.clone();
            scaled.png_scale = scale;
            return self.export_cancellable(doc, &scaled, assets, cancel);
        }
        self.export_cancellable(doc, request, assets, cancel)
    }

    /// Exports a whole document in canonical YAML/JSON or multi-page Draw.io format (`WLP-4`).
    ///
    /// Canonical YAML/JSON serializes cleanly on page-less or warning-bearing documents unless
    /// `req.block_on_errors` or `req.strict_aws` is set; `DrawioMultipage` enforces validation
    /// and lays out all pages before rendering `<mxfile>`.
    pub fn export_document(
        &self,
        doc: &ArchitectureDocument,
        req: &DocumentExportRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        run_document_export(self.catalog, doc, req, cancel)
    }

    /// Exports a whole document while enforcing the shared non-PNG `scale == 1.0` guard (`SPEC.md §3.7`).
    pub fn export_document_with_scale(
        &self,
        doc: &ArchitectureDocument,
        req: &DocumentExportRequest,
        scale: f32,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        validate_document_export_scale(scale)?;
        run_document_export(self.catalog, doc, req, cancel)
    }
}

pub(crate) fn validate_and_layout_page(
    catalog: &CatalogRegistry,
    doc: &ArchitectureDocument,
    page_id: Option<&str>,
    validator_options: ValidatorOptions,
    layout_options: &LayoutOptions,
    measurer: &dyn TextMeasurer,
    should_cancel: &dyn Fn() -> bool,
) -> Result<(ValidationReport, LayoutResult), ApplicationError> {
    let validation = ArchitectureValidator::new(catalog).validate(doc, validator_options);
    if validation.has_errors() {
        return Err(ApplicationError::ValidationBlocked { report: validation });
    }
    let resolved_page = match page_id {
        Some(pid) => pid.to_string(),
        None => doc.pages.first().map(|p| p.id.clone()).ok_or_else(|| {
            ApplicationError::PageNotFound {
                page_id: "<first>".to_string(),
            }
        })?,
    };
    let layout = layout_page(doc, &resolved_page, layout_options, measurer, should_cancel)?;
    Ok((validation, layout))
}

/// Builds a PNG `ExportOutput` by rasterizing the pure SVG first.
fn export_png_output(
    doc: &ArchitectureDocument,
    layout: &LayoutResult,
    request: &ExportArchitectureRequest,
    assets: &dyn IconAssetProvider,
    catalog: &CatalogRegistry,
) -> Result<ExportOutput, ApplicationError> {
    #[cfg(feature = "png")]
    {
        Ok(p2a_export::export_png_output(
            doc,
            layout,
            catalog,
            assets,
            &SvgExportOptions {
                theme: request.theme,
                edge_routing: request.edge_routing,
                include_trace_attributes: false,
            },
            &p2a_export::PngExportOptions {
                scale: request.png_scale,
                ..Default::default()
            },
        )?)
    }
    #[cfg(not(feature = "png"))]
    {
        let _ = (doc, layout, request, assets, catalog);
        Err(ApplicationError::Export(ExportError::PngFeatureDisabled))
    }
}

/// Output of `ImportArchitecture`: canonical preview document plus validation report.
#[derive(Debug, Clone)]
pub struct ImportArchitectureResult {
    pub import: ImportOutput,
    pub validation: ValidationReport,
}

/// Stateless service importing foreign Draw.io payloads as validated canonical previews.
#[derive(Debug)]
pub struct ImportArchitectureService<'a> {
    catalog: &'a CatalogRegistry,
}

impl<'a> ImportArchitectureService<'a> {
    pub fn new(catalog: &'a CatalogRegistry) -> Self {
        Self { catalog }
    }

    /// Executes `ImportArchitecture`: parse Draw.io -> canonicalize -> validate -> return preview.
    ///
    /// The returned output always carries `requires_approval = true`; persisting it
    /// is the caller's responsibility and must be gated on explicit approval (AGENTS.md §8).
    pub fn import_drawio(
        &self,
        bytes: &[u8],
        options: &DrawioImportOptions,
        validator_options: ValidatorOptions,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        let mut import = import_drawio(bytes, options)?;
        import.document = p2a_schema::canonicalize_document(&import.document);
        let validator = ArchitectureValidator::new(self.catalog);
        let validation = validator.validate(&import.document, validator_options);
        Ok(ImportArchitectureResult { import, validation })
    }
}
