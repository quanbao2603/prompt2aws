//! Narrow layout, export, bundle preparation, Draw.io/IaC import, and SVG icon resolution facade (`S2-2`).

use std::sync::Arc;

use p2a_export::{DrawioImportOptions, MermaidImportOptions};
use p2a_layout::LayoutOptions;
use p2a_ports::CancellationCheck;
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome, TopologyPatch};
use p2a_schema::{ArchitectureDocument, ValidationReport};
use p2a_validator::ValidatorOptions;

use crate::catalog_service::CatalogService;
use crate::render_export::iac_service::{IacImportPreviewBundle, IacService};
use crate::render_export::multipage_bundle::PreparedMultipageBundle;
use crate::render_export::{
    DocumentExportRequest, DocumentExportResult, ExportArchitectureRequest,
    ExportArchitectureResult, ExportArchitectureService, ExportOptionsParser,
    ImportArchitectureResult, ImportArchitectureService, LayoutService, LruLayoutCache,
    MultipageBundleExportService, MultipageBundleRequest, PngPreviewRequest, PngPreviewResult,
    RenderArchitectureRequest, RenderArchitectureResult,
};
use crate::workspace_service::proposals::document_import::{
    DocumentImportService, ImportYamlOrJsonOutcome, ImportYamlOrJsonRequest,
};
use crate::ApplicationError;

/// Non-mutating rendered preview for an `iac_to_diagram` topology patch (`W-P2-3`).
#[derive(Debug, Clone)]
pub struct DriftPreviewDiagramOutcome {
    pub proposed_document: ArchitectureDocument,
    pub layouts: Vec<p2a_layout::LayoutResult>,
    pub validation: ValidationReport,
    pub diff: Option<p2a_ai::TopologyDiffSummary>,
}

/// Narrow inbound port for validation, layout, export, bundle prep, and format imports (`S2-2`).
pub trait RenderExportPort {
    fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError>;

    fn export_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError>;

    fn export_architecture_with_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        explicit_scale: Option<f32>,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError>;

    fn export_document(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError>;

    fn export_document_with_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        scale: f32,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError>;

    fn prepare_multipage_bundle(
        &self,
        doc: &ArchitectureDocument,
        request: &MultipageBundleRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<PreparedMultipageBundle, ApplicationError>;

    fn export_png_preview(
        &self,
        doc: &ArchitectureDocument,
        request: &PngPreviewRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<PngPreviewResult, ApplicationError>;

    fn import_iac_preview_with_layout(
        &self,
        source_kind: &str,
        source_id: &str,
        content: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacImportPreviewBundle, ApplicationError>;

    fn import_drawio_preview(
        &self,
        bytes: &[u8],
        options: &DrawioImportOptions,
        validator_options: ValidatorOptions,
    ) -> Result<ImportArchitectureResult, ApplicationError>;
}

/// Cohesive facade owning cached layout, diagram export, multi-page bundle prep, and Draw.io/IaC import (`S2-2`).
#[derive(Clone)]
pub struct RenderExportFacade<'a> {
    pub(crate) catalog: &'a Arc<CatalogService>,
    pub(crate) iac: &'a IacService,
    pub(crate) layout_cache: &'a Arc<LruLayoutCache>,
}

impl std::fmt::Debug for RenderExportFacade<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenderExportFacade").finish()
    }
}

impl RenderExportFacade<'_> {
    pub fn layout_cache(&self) -> &Arc<LruLayoutCache> {
        self.layout_cache
    }

    pub fn parse_theme(raw: Option<&str>) -> Result<ThemePreset, ApplicationError> {
        ExportOptionsParser::parse_theme_opt(raw)
    }

    pub fn parse_edge_routing(raw: Option<&str>) -> Result<EdgeRoutingStyle, ApplicationError> {
        ExportOptionsParser::parse_edge_routing_opt(raw)
    }

    pub fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        LayoutService::with_cache(&snap, Arc::clone(self.layout_cache))
            .render_architecture_cancellable(doc, request, cancel)
    }

    pub fn export_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        let assets = self.catalog.icon_asset_provider();
        ExportArchitectureService::with_cache(&snap, Arc::clone(self.layout_cache))
            .export_cancellable(doc, request, &assets, cancel)
    }

    pub fn export_architecture_with_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        explicit_scale: Option<f32>,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        let assets = self.catalog.icon_asset_provider();
        ExportArchitectureService::with_cache(&snap, Arc::clone(self.layout_cache))
            .export_with_explicit_scale(doc, request, explicit_scale, &assets, cancel)
    }

    pub fn export_document(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        let assets = self.catalog.icon_asset_provider();
        ExportArchitectureService::with_cache(&snap, Arc::clone(self.layout_cache))
            .export_document_with_assets(doc, request, &assets, cancel)
    }

    pub fn export_document_with_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        scale: f32,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        let assets = self.catalog.icon_asset_provider();
        ExportArchitectureService::with_cache(&snap, Arc::clone(self.layout_cache))
            .export_document_with_scale_and_assets(doc, request, scale, &assets, cancel)
    }

    pub fn prepare_multipage_bundle(
        &self,
        doc: &ArchitectureDocument,
        request: &MultipageBundleRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<PreparedMultipageBundle, ApplicationError> {
        let snap = self.catalog.snapshot();
        let assets = self.catalog.icon_asset_provider();
        MultipageBundleExportService::prepare_bundle(
            &snap,
            Some(self.layout_cache),
            doc,
            &assets,
            request,
            cancel,
        )
    }

    pub fn export_png_preview(
        &self,
        doc: &ArchitectureDocument,
        request: &PngPreviewRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<PngPreviewResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        let assets = self.catalog.icon_asset_provider();
        ExportArchitectureService::with_cache(&snap, Arc::clone(self.layout_cache))
            .export_png_preview_cancellable(doc, request, &assets, cancel)
    }

    pub fn import_iac_preview_with_layout(
        &self,
        source_kind: &str,
        source_id: &str,
        content: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacImportPreviewBundle, ApplicationError> {
        self.iac.import_iac_preview_with_layout_cached(
            source_kind,
            source_id,
            content,
            Some(Arc::clone(self.layout_cache)),
            cancel,
        )
    }

    pub fn import_drawio_preview(
        &self,
        bytes: &[u8],
        options: &DrawioImportOptions,
        validator_options: ValidatorOptions,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ImportArchitectureService::new(&snap).import_drawio(bytes, options, validator_options)
    }

    pub fn import_mermaid_preview(
        &self,
        input: &str,
        options: &MermaidImportOptions,
        validator_options: ValidatorOptions,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ImportArchitectureService::new(&snap).import_mermaid(input, options, validator_options)
    }

    pub fn preview_yaml_or_json(
        &self,
        req: ImportYamlOrJsonRequest,
        actor: &p2a_ports::ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<ImportYamlOrJsonOutcome, ApplicationError> {
        DocumentImportService::new(Arc::clone(self.catalog)).import_yaml_or_json(
            None,
            req,
            actor,
            now_epoch_secs,
        )
    }

    pub fn default_layout_options() -> LayoutOptions {
        LayoutOptions::default()
    }

    /// Applies a `TopologyPatch` in memory, summarizes the diff, and renders the proposed diagram
    /// layout without mutating persisted state (`W-P2-3`).
    pub fn preview_topology_patch_diagram(
        &self,
        doc: &ArchitectureDocument,
        patch: &TopologyPatch,
        cancel: &dyn CancellationCheck,
    ) -> Result<DriftPreviewDiagramOutcome, ApplicationError> {
        let page_id = patch.target_page_id.clone();
        let diff = doc
            .pages
            .iter()
            .find(|p| p.id == page_id)
            .map(|page| p2a_ai::summarize_topology_patch(page, patch));
        let proposed_document = match apply_topology_patch(doc, patch)? {
            PatchApplyOutcome::Applied { document, .. } => *document,
            PatchApplyOutcome::Conflict { conflict } => {
                return Err(ApplicationError::Conflict {
                    code: "PATCH_CONFLICT",
                    message: conflict.message,
                });
            }
        };
        let rendered = self.render_architecture(
            &proposed_document,
            &RenderArchitectureRequest {
                page_id: Some(page_id),
                ..Default::default()
            },
            cancel,
        )?;
        Ok(DriftPreviewDiagramOutcome {
            proposed_document,
            layouts: rendered.layouts,
            validation: rendered.validation,
            diff,
        })
    }
}

impl RenderExportPort for RenderExportFacade<'_> {
    fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        Self::render_architecture(self, doc, request, cancel)
    }

    fn export_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        Self::export_architecture(self, doc, request, cancel)
    }

    fn export_architecture_with_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        explicit_scale: Option<f32>,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        Self::export_architecture_with_scale(self, doc, request, explicit_scale, cancel)
    }

    fn export_document(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        Self::export_document(self, doc, request, cancel)
    }

    fn export_document_with_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        scale: f32,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        Self::export_document_with_scale(self, doc, request, scale, cancel)
    }

    fn prepare_multipage_bundle(
        &self,
        doc: &ArchitectureDocument,
        request: &MultipageBundleRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<PreparedMultipageBundle, ApplicationError> {
        Self::prepare_multipage_bundle(self, doc, request, cancel)
    }

    fn export_png_preview(
        &self,
        doc: &ArchitectureDocument,
        request: &PngPreviewRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<PngPreviewResult, ApplicationError> {
        Self::export_png_preview(self, doc, request, cancel)
    }

    fn import_iac_preview_with_layout(
        &self,
        source_kind: &str,
        source_id: &str,
        content: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacImportPreviewBundle, ApplicationError> {
        Self::import_iac_preview_with_layout(self, source_kind, source_id, content, cancel)
    }

    fn import_drawio_preview(
        &self,
        bytes: &[u8],
        options: &DrawioImportOptions,
        validator_options: ValidatorOptions,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        Self::import_drawio_preview(self, bytes, options, validator_options)
    }
}
