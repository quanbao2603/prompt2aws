//! Stateless Draw.io XML import preview service (`S2-3`).

use p2a_catalog::CatalogRegistry;
use p2a_export::{
    import_drawio, import_mermaid, DrawioImportOptions, ImportOutput, MermaidImportOptions,
};
use p2a_schema::{canonicalize_document, ValidationReport};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use crate::ApplicationError;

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
        import.document = canonicalize_document(&import.document);
        let validation =
            ArchitectureValidator::new(self.catalog).validate(&import.document, validator_options);
        Ok(ImportArchitectureResult { import, validation })
    }

    /// Executes `ImportArchitecture` for Mermaid text: parse -> canonicalize -> validate preview.
    pub fn import_mermaid(
        &self,
        input: &str,
        options: &MermaidImportOptions,
        validator_options: ValidatorOptions,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        let mut import = import_mermaid(input, self.catalog, options)?;
        import.document = canonicalize_document(&import.document);
        let validation =
            ArchitectureValidator::new(self.catalog).validate(&import.document, validator_options);
        Ok(ImportArchitectureResult { import, validation })
    }
}
