//! Pure validation, layout, export, and Draw.io import use-case services (pure core).

use std::sync::{Mutex, OnceLock};

use p2a_catalog::CatalogRegistry;
#[cfg(not(feature = "png"))]
use p2a_export::ExportError;
use p2a_export::{
    export_drawio, export_mermaid, export_svg, import_drawio, DrawioExportOptions,
    DrawioImportOptions, ExportOutput, IconAssetProvider, ImportOutput, MermaidExportOptions,
    SvgExportOptions,
};
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions, LayoutResult, TextMeasurer};
use p2a_ports::{CancellationCheck, PortError};
use p2a_schema::{canonicalize_document, fingerprint_full, ArchitectureDocument, ValidationReport};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use crate::document_export::{run_document_export, validate_document_export_scale};
pub use crate::document_export::{
    CanonicalExportFormat, DocumentExportRequest, DocumentExportResult,
};
use crate::render_export_preview::run_png_preview_export;
pub use crate::render_export_preview::{PngPreviewRequest, PngPreviewResult};
use crate::ApplicationError;

type LayoutCacheKey = (String, String, String, String);

struct LruLayoutCache(Vec<(LayoutCacheKey, LayoutResult)>);

impl LruLayoutCache {
    fn lock() -> std::sync::MutexGuard<'static, Self> {
        static CACHE: OnceLock<Mutex<LruLayoutCache>> = OnceLock::new();
        let guard = CACHE.get_or_init(|| Mutex::new(Self(Vec::with_capacity(48))));
        guard.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn get(&mut self, key: &LayoutCacheKey) -> Option<LayoutResult> {
        let idx = self.0.iter().position(|(k, _)| k == key)?;
        let entry = self.0.remove(idx);
        self.0.push(entry);
        self.0.last().map(|(_, res)| res.clone())
    }

    fn put(&mut self, key: LayoutCacheKey, val: LayoutResult) {
        if let Some(idx) = self.0.iter().position(|(k, _)| k == &key) {
            self.0.remove(idx);
        } else if self.0.len() >= 48 {
            self.0.remove(0);
        }
        self.0.push((key, val));
    }
}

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

    /// Validates `doc` via `p2a-validator` first, then computes deterministic layout.
    pub fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        self.render_architecture_with(doc, request, &ApproxTextMeasurer, &|| false)
    }

    pub fn render_architecture_cancellable(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        self.render_architecture_with_cancellable(doc, request, &ApproxTextMeasurer, cancel)
    }

    pub fn render_architecture_with_cancellable(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        measurer: &dyn TextMeasurer,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        self.render_architecture_with(doc, request, measurer, &|| cancel.is_cancelled())
    }

    pub fn render_architecture_with(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        measurer: &dyn TextMeasurer,
        should_cancel: &dyn Fn() -> bool,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        let validation =
            ArchitectureValidator::new(self.catalog).validate(doc, request.validator_options);
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }
        let layouts = cached_layout_pages(
            self.catalog,
            doc,
            request.page_id.as_deref(),
            &request.layout_options,
            measurer,
            should_cancel,
        )?;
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
        run_png_preview_export(self.catalog, doc, request, assets, cancel)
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
        if request.format != ExportFormat::Png {
            validate_document_export_scale(scale)?;
        }
        let mut scaled = request.clone();
        scaled.png_scale = scale;
        self.export_cancellable(doc, &scaled, assets, cancel)
    }

    /// Exports a whole document in canonical YAML/JSON or multi-page Draw.io format.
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
    let resolved = page_id
        .map(str::to_string)
        .or_else(|| doc.pages.first().map(|p| p.id.clone()))
        .ok_or(ApplicationError::PageNotFound {
            page_id: "<first>".into(),
        })?;
    let mut res = LayoutService::new(catalog).render_architecture_with(
        doc,
        &RenderArchitectureRequest {
            page_id: Some(resolved.clone()),
            validator_options,
            layout_options: layout_options.clone(),
        },
        measurer,
        should_cancel,
    )?;
    let layout = res
        .layouts
        .pop()
        .ok_or(ApplicationError::PageNotFound { page_id: resolved })?;
    Ok((res.validation, layout))
}

fn cached_layout_pages(
    catalog: &CatalogRegistry,
    doc: &ArchitectureDocument,
    page_id: Option<&str>,
    options: &LayoutOptions,
    measurer: &dyn TextMeasurer,
    should_cancel: &dyn Fn() -> bool,
) -> Result<Vec<LayoutResult>, ApplicationError> {
    let check_cancel = || {
        (!should_cancel())
            .then_some(())
            .ok_or_else(|| ApplicationError::Port(PortError::cancelled()))
    };
    check_cancel()?;
    options.validate()?;
    let canonical = canonicalize_document(doc);
    let fp = fingerprint_full(&canonical)?;
    let opt_hash = options.canonical_hash()?;
    let cat_hash = &catalog.catalog().content_hash;
    let target_ids: Vec<String> = page_id
        .map(|p| vec![p.to_string()])
        .unwrap_or_else(|| canonical.pages.iter().map(|p| p.id.clone()).collect());
    let mut results = Vec::with_capacity(target_ids.len());
    for pid in target_ids {
        check_cancel()?;
        let key = (fp.clone(), pid.clone(), opt_hash.clone(), cat_hash.clone());
        if let Some(hit) = LruLayoutCache::lock().get(&key) {
            check_cancel()?;
            results.push(hit);
            continue;
        }
        let res = layout_page(&canonical, &pid, options, measurer, should_cancel)?;
        check_cancel()?;
        LruLayoutCache::lock().put(key, res.clone());
        results.push(res);
    }
    Ok(results)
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

    /// Executes `ImportArchitecture`: parse Draw.io -> canonicalize -> validate preview
    /// (`requires_approval = true`; persisting requires explicit approval).
    pub fn import_drawio(
        &self,
        bytes: &[u8],
        options: &DrawioImportOptions,
        validator_options: ValidatorOptions,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        let mut import = import_drawio(bytes, options)?;
        import.document = p2a_schema::canonicalize_document(&import.document);
        let validation =
            ArchitectureValidator::new(self.catalog).validate(&import.document, validator_options);
        Ok(ImportArchitectureResult { import, validation })
    }
}
