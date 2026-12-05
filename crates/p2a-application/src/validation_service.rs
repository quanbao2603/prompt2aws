//! Standalone `ValidateArchitecture` application use-case service (`P0-6`, `P1-3`).
//!
//! Reads the live `CatalogRegistry` snapshot from `CatalogService` so every validation call
//! reflects synced official AWS icons without bypassing `p2a-application`. Pure & WASM-clean.

use std::sync::Arc;

use p2a_schema::{ArchitectureDocument, ValidationReport};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use crate::catalog_service::CatalogService;
use crate::ApplicationError;

/// Application service orchestrating 4-layer architecture validation against the live catalog.
#[derive(Debug, Clone)]
pub struct ValidationService {
    catalog: Arc<CatalogService>,
}

impl ValidationService {
    pub fn new(catalog: Arc<CatalogService>) -> Self {
        Self { catalog }
    }

    /// Runs full 4-layer `ArchitectureValidator` against the live `CatalogService` snapshot.
    pub fn validate_document(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> ValidationReport {
        let snap = self.catalog.snapshot();
        ArchitectureValidator::new(&snap).validate(doc, options)
    }

    /// Convenience helper validating with `ValidatorOptions::default()`.
    pub fn validate_document_default(&self, doc: &ArchitectureDocument) -> ValidationReport {
        self.validate_document(doc, ValidatorOptions::default())
    }

    /// Validates `doc` and returns `Err(ApplicationError::ValidationBlocked)` on any blocking error.
    pub fn validate_or_block(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> Result<ValidationReport, ApplicationError> {
        let report = self.validate_document(doc, options);
        if report.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report });
        }
        Ok(report)
    }
}
