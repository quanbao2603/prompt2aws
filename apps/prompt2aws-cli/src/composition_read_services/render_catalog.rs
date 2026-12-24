//! Catalog, validation, render/export, import, and runtime descriptor methods for [`super::CliReadServices`].

use p2a_application::{
    ApplicationError, CatalogSummaryInfo, DocumentExportRequest, DocumentExportResult,
    DrawioImportOptions, ExportArchitectureRequest, ExportArchitectureResult,
    ImportArchitectureResult, LoopbackRuntimeDescriptor, MermaidImportOptions,
    MultipageBundleRequest, PreparedMultipageBundle, RenderArchitectureRequest,
    RenderArchitectureResult,
};
use p2a_ports::CancellationCheck;
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::{ArchitectureDocument, ValidationReport};

use super::CliReadServices;

impl CliReadServices<'_> {
    pub fn catalog_summary(&self) -> CatalogSummaryInfo {
        self.0.document_queries().catalog_summary()
    }

    pub fn catalog_asset_mode_str(&self) -> String {
        self.0.document_queries().catalog_summary().asset_mode
    }

    pub fn search_catalog(&self, query: &str, limit: usize) -> Vec<CatalogIconEntry> {
        self.0.document_queries().search_catalog(query, limit)
    }

    pub fn validate_document(
        &self,
        doc: &ArchitectureDocument,
        strict_aws: bool,
        include_best_practices: bool,
    ) -> ValidationReport {
        let mut req = RenderArchitectureRequest::default();
        req.validator_options.strict_aws = strict_aws;
        req.validator_options.include_best_practices = include_best_practices;
        self.0
            .document_queries()
            .validate_document(doc, req.validator_options)
    }

    pub fn prepare_multipage_bundle(
        &self,
        doc: &ArchitectureDocument,
        req: &MultipageBundleRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<PreparedMultipageBundle, ApplicationError> {
        self.0
            .render_export()
            .prepare_multipage_bundle(doc, req, cancel)
    }

    pub fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        self.0
            .render_export()
            .render_architecture(doc, request, cancel)
    }

    pub fn export_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        self.0
            .render_export()
            .export_architecture(doc, request, cancel)
    }

    pub fn export_architecture_with_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        explicit_scale: Option<f32>,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        self.0
            .render_export()
            .export_architecture_with_scale(doc, request, explicit_scale, cancel)
    }

    pub fn export_document_with_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        scale: f32,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        self.0
            .render_export()
            .export_document_with_scale(doc, request, scale, cancel)
    }

    pub fn import_drawio_preview(
        &self,
        bytes: &[u8],
        options: &DrawioImportOptions,
        strict_aws: bool,
        include_best_practices: bool,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        let mut req = RenderArchitectureRequest::default();
        req.validator_options.strict_aws = strict_aws;
        req.validator_options.include_best_practices = include_best_practices;
        self.0
            .render_export()
            .import_drawio_preview(bytes, options, req.validator_options)
    }

    pub fn import_mermaid_preview(
        &self,
        input: &str,
        options: &MermaidImportOptions,
        strict_aws: bool,
        include_best_practices: bool,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        let mut req = RenderArchitectureRequest::default();
        req.validator_options.strict_aws = strict_aws;
        req.validator_options.include_best_practices = include_best_practices;
        self.0
            .render_export()
            .import_mermaid_preview(input, options, req.validator_options)
    }

    pub fn read_verified_runtime_descriptor(
        &self,
    ) -> Result<Option<LoopbackRuntimeDescriptor>, ApplicationError> {
        self.0
            .proposal_workflow()
            .handoff()
            .read_verified_descriptor()
    }
}
