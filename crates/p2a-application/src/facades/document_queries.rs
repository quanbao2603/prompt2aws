//! Narrow read-only document, sample, catalog, validation, and watch query facade (`S2-2`).

use std::sync::Arc;

use p2a_ports::{DocumentReadPort, DocumentSummary, PortError, WorkspaceWatermarkPort};
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::{ArchitectureDocument, ValidationReport};
use p2a_validator::ValidatorOptions;

use crate::catalog_metadata::CatalogMetadataResponse;
use crate::catalog_service::{CatalogService, CatalogSummaryInfo};
use crate::sample_service::{SampleDocumentService, SampleTemplateSpec};
use crate::validation_service::ValidationService;
use crate::workspace_watch::WorkspaceChangeWatchService;
use crate::ApplicationError;

/// Narrow inbound port for read-only document, sample, validation, and catalog queries (`S2-2`).
pub trait DocumentQueryPort {
    fn list_documents(&self) -> Result<Vec<DocumentSummary>, ApplicationError>;
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, ApplicationError>;
    fn resolve_sample(&self, key: &str) -> Option<SampleTemplateSpec>;
    fn search_catalog(&self, query: &str, limit: usize) -> Vec<CatalogIconEntry>;
    fn catalog_metadata(&self) -> CatalogMetadataResponse;
    fn validate_document(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> ValidationReport;
    fn workspace_change_watermark(&self) -> Result<(u64, u64), ApplicationError>;
}

/// Cohesive read-only facade for documents, samples, catalog queries, validation, and watch watermarks (`S2-2`).
#[derive(Clone)]
pub struct DocumentQueries<'a> {
    pub(crate) catalog: &'a Arc<CatalogService>,
    pub(crate) validator: &'a ValidationService,
    pub(crate) doc_reads: &'a dyn DocumentReadPort,
    pub(crate) watermark: Option<&'a Arc<dyn WorkspaceWatermarkPort>>,
}

impl std::fmt::Debug for DocumentQueries<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocumentQueries").finish()
    }
}

impl DocumentQueries<'_> {
    pub fn list_documents(&self) -> Result<Vec<DocumentSummary>, ApplicationError> {
        self.doc_reads
            .list_documents()
            .map_err(ApplicationError::Port)
    }

    pub fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, ApplicationError> {
        self.doc_reads
            .get_document(id)
            .map_err(ApplicationError::Port)
    }

    pub fn resolve_sample(&self, key: &str) -> Option<SampleTemplateSpec> {
        SampleDocumentService::resolve_sample(key)
    }

    pub fn list_sample_keys(&self) -> &'static [&'static str] {
        crate::sample_templates::CANONICAL_SAMPLE_KEYS
    }

    pub fn search_catalog(&self, query: &str, limit: usize) -> Vec<CatalogIconEntry> {
        self.catalog.search_or_browse(query, limit)
    }

    pub fn catalog_metadata(&self) -> CatalogMetadataResponse {
        self.catalog.metadata()
    }

    pub fn catalog_summary(&self) -> CatalogSummaryInfo {
        self.catalog.summary()
    }

    pub fn validate_document(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> ValidationReport {
        self.validator.validate_document(doc, options)
    }

    /// Returns a [`WorkspaceChangeWatchService`] when backed by [`WorkspaceWatermarkPort`].
    pub fn watch_service(&self) -> Option<WorkspaceChangeWatchService> {
        self.watermark
            .map(|w| WorkspaceChangeWatchService::new(Arc::clone(w)))
    }

    pub fn workspace_change_watermark(&self) -> Result<(u64, u64), ApplicationError> {
        let Some(svc) = self.watch_service() else {
            return Err(ApplicationError::Port(PortError::not_supported(
                "workspace change watermark port is not configured",
            )));
        };
        svc.current_watermark()
    }
}

impl DocumentQueryPort for DocumentQueries<'_> {
    fn list_documents(&self) -> Result<Vec<DocumentSummary>, ApplicationError> {
        Self::list_documents(self)
    }

    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, ApplicationError> {
        Self::get_document(self, id)
    }

    fn resolve_sample(&self, key: &str) -> Option<SampleTemplateSpec> {
        Self::resolve_sample(self, key)
    }

    fn search_catalog(&self, query: &str, limit: usize) -> Vec<CatalogIconEntry> {
        Self::search_catalog(self, query, limit)
    }

    fn catalog_metadata(&self) -> CatalogMetadataResponse {
        Self::catalog_metadata(self)
    }

    fn validate_document(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> ValidationReport {
        Self::validate_document(self, doc, options)
    }

    fn workspace_change_watermark(&self) -> Result<(u64, u64), ApplicationError> {
        Self::workspace_change_watermark(self)
    }
}
