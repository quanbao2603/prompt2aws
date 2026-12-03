//! Application use-case orchestration layer (`p2a-application`).
//!
//! Minimal Hexagonal seam introduced in Phase 2A (D5 / H3): orchestrates
//! `p2a-validator` followed by `p2a-layout` without any filesystem, HTTP, CLI,
//! or persistence dependencies. Pure and WASM-compatible.

pub mod ai_service;
pub mod cloud_service;
pub mod governance_service;
pub mod pricing_service;
pub mod workspace_service;

pub use ai_service::{
    AiArchitectureService, AiProposalPreview, CommitProposalRequest, CommitProposalResult,
    GenerateTopologyRequest, PatchTopologyRequest, ProposalAuditEvent, ProposalProvenance,
};
pub use cloud_service::{
    map_discovered_graph_to_document, merge_discovered_into_existing, CloudDiscoveryService,
    DiscoveryMergeSummary, DiscoveryPreview, DiscoveryProvenance,
};
pub use governance_service::{
    ArchitectureGovernanceService, ArchitectureReviewBundle, PatchGuardrailPreview,
    SourceComparisonBundle,
};
pub use pricing_service::{
    compare_pricing_reports, compute_cost_delta, estimate_architecture_cost_offline,
    CostDeltaReport, NodeCostLine, PricingDiscrepancy, PricingReport, OFFLINE_PRICE_SNAPSHOT_DATE,
    OFFLINE_PRICE_TTL_DAYS, PRICING_ENGINE_VERSION,
};
pub use workspace_service::{
    ApplyLayoutCommandResult, ApplyTopologyCommandResult, RestoreVersionResult,
    WorkspaceDocumentService,
};

use p2a_ai::AiError;
use p2a_catalog::CatalogRegistry;
use p2a_export::{
    export_drawio, export_mermaid, export_svg, import_drawio, DrawioExportOptions, ExportError,
    MermaidExportOptions, SvgExportOptions,
};
use p2a_layout::{
    layout_document, layout_page, ApproxTextMeasurer, LayoutError, LayoutOptions, LayoutResult,
    TextMeasurer,
};
use p2a_ports::PortError;
use p2a_schema::{ArchitectureDocument, ValidationReport};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};
use thiserror::Error;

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

/// Typed application error for `RenderArchitecture`.
#[derive(Debug, Error)]
pub enum ApplicationError {
    #[error("architecture validation blocked layout with {} error(s)", report.errors().count())]
    ValidationBlocked { report: ValidationReport },

    #[error("layout engine failed: {0}")]
    Layout(#[from] LayoutError),

    #[error("export failed: {0}")]
    Export(#[from] ExportError),

    #[error("requested page '{page_id}' was not found in the document")]
    PageNotFound { page_id: String },

    #[error("AI semantic engine failed: {0}")]
    Ai(#[from] AiError),

    #[error(
        "Edit Gate conflict: expected revision {expected_revision} ({expected_fingerprint}), found revision {actual_revision} ({actual_fingerprint})"
    )]
    EditGateConflict {
        expected_revision: u64,
        actual_revision: u64,
        expected_fingerprint: String,
        actual_fingerprint: String,
    },

    #[error("approval policy rejected operation: {reason}")]
    ApprovalRejected { reason: String },

    #[error("port error: {0}")]
    Port(#[from] PortError),
}

impl ApplicationError {
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::ValidationBlocked { .. } => "APP_VALIDATION_BLOCKED",
            Self::Layout(err) => err.error_code(),
            Self::Export(err) => err.error_code(),
            Self::PageNotFound { .. } => "APP_PAGE_NOT_FOUND",
            Self::Ai(err) => err.code(),
            Self::EditGateConflict { .. } => "APP_EDIT_GATE_CONFLICT",
            Self::ApprovalRejected { .. } => "APP_APPROVAL_REJECTED",
            Self::Port(err) => err.code,
        }
    }

    pub fn is_retryable(&self) -> bool {
        match self {
            Self::ValidationBlocked { .. }
            | Self::PageNotFound { .. }
            | Self::EditGateConflict { .. }
            | Self::ApprovalRejected { .. } => false,
            Self::Layout(err) => err.is_retryable(),
            Self::Export(err) => err.is_retryable(),
            Self::Ai(err) => err.is_retryable(),
            Self::Port(err) => err.is_retryable(),
        }
    }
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

pub use p2a_export::{
    DrawioImportOptions, ExportOutput, IconAssetProvider, ImportOutput, NoIconAssets,
};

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

    /// Variant accepting a custom `TextMeasurer` and cancellation callback.
    pub fn export_with(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        assets: &dyn IconAssetProvider,
        measurer: &dyn TextMeasurer,
        should_cancel: &dyn Fn() -> bool,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        let validator = ArchitectureValidator::new(self.catalog);
        let validation = validator.validate(doc, request.validator_options);
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        let page_id = match request.page_id.clone() {
            Some(pid) => pid,
            None => doc.pages.first().map(|p| p.id.clone()).ok_or_else(|| {
                ApplicationError::PageNotFound {
                    page_id: "<first>".to_string(),
                }
            })?,
        };

        let layout = layout_page(
            doc,
            &page_id,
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
        let svg_output = export_svg(
            doc,
            layout,
            catalog,
            assets,
            &SvgExportOptions {
                theme: request.theme,
                edge_routing: request.edge_routing,
                include_trace_attributes: false,
            },
        )?;
        let svg_text = svg_output.as_str().unwrap_or_default();
        let png_bytes = p2a_export::export_png(
            svg_text,
            &p2a_export::PngExportOptions {
                scale: request.png_scale,
                ..Default::default()
            },
        )?;
        Ok(ExportOutput {
            format: "png".to_string(),
            mime_type: "image/png".to_string(),
            bytes: png_bytes,
            fidelity: svg_output.fidelity,
            provenance: svg_output.provenance,
            warnings: svg_output.warnings,
        })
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
