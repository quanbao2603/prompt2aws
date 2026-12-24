//! Document parsing, structural resource limits, and deterministic schema migration (`1.1 -> 1.2`).

pub mod limits;
pub mod normalize;

use serde::{Deserialize, Serialize};

use crate::error::{error_codes, SchemaError, ValidationReport};
use crate::model::ArchitectureDocument;
use crate::validation::validate_document;

pub use limits::{
    check_document_limits, DocumentLimits, MAX_AI_PAGE_DESCRIPTION_BYTES,
    MAX_DOCUMENT_DESCRIPTION_BYTES, MAX_EDGE_DESCRIPTION_BYTES,
};

use limits::enforce_input_size;
use normalize::{normalize_and_migrate, RawDocumentInput};

/// Deterministic report produced during schema normalization and `1.1 -> 1.2` migration (Refactor R3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReport {
    pub source_schema_version: u32,
    pub source_spec_revision: String,
    pub target_schema_version: u32,
    pub target_spec_revision: String,
    pub migrated: bool,
    pub changed_fields: Vec<String>,
    pub warnings: Vec<String>,
    pub preserved_opaque_pages: usize,
    pub preserved_extensions: usize,
}

fn parse_yaml_raw(input: &str, limits: DocumentLimits) -> Result<RawDocumentInput, SchemaError> {
    let options = serde_saphyr::options! {
        duplicate_keys: serde_saphyr::DuplicateKeyPolicy::Error,
        strict_booleans: true,
        budget: serde_saphyr::budget! {
            max_depth: limits.max_nesting_depth.saturating_add(16).max(32),
            max_documents: 1,
        },
    };
    serde_saphyr::from_str_with_options(input, options).map_err(|err| SchemaError::Parse {
        code: error_codes::PARSE_YAML_FAILED,
        message: err.to_string(),
    })
}

/// Parses a YAML string into a normalized `ArchitectureDocument` (without silently mutating `spec_revision`).
/// Rejects future `schema_version`, unsupported future `spec_revision`, and limit violations.
pub fn parse_yaml(input: &str) -> Result<ArchitectureDocument, SchemaError> {
    let limits = DocumentLimits::default();
    enforce_input_size(input.len(), limits)?;
    let raw = parse_yaml_raw(input, limits)?;
    normalize_and_migrate(raw, limits, false).map(|(doc, _)| doc)
}

/// Parses YAML, performs explicit `1.1 -> 1.2` migration if needed, and returns its `MigrationReport`.
pub fn parse_yaml_with_report(
    input: &str,
) -> Result<(ArchitectureDocument, MigrationReport), SchemaError> {
    parse_yaml_with_limits(input, DocumentLimits::default())
}

/// Parses YAML enforcing custom `DocumentLimits` and explicit migration returning a `MigrationReport`.
pub fn parse_yaml_with_limits(
    input: &str,
    limits: DocumentLimits,
) -> Result<(ArchitectureDocument, MigrationReport), SchemaError> {
    enforce_input_size(input.len(), limits)?;
    let raw = parse_yaml_raw(input, limits)?;
    normalize_and_migrate(raw, limits, true)
}

/// Parses a JSON string into a normalized `ArchitectureDocument` (without silently mutating `spec_revision`).
/// Rejects future `schema_version`, unsupported future `spec_revision`, and limit violations.
pub fn parse_json(input: &str) -> Result<ArchitectureDocument, SchemaError> {
    enforce_input_size(input.len(), DocumentLimits::default())?;
    let raw: RawDocumentInput = serde_json::from_str(input).map_err(|err| SchemaError::Parse {
        code: error_codes::PARSE_JSON_FAILED,
        message: err.to_string(),
    })?;
    normalize_and_migrate(raw, DocumentLimits::default(), false).map(|(doc, _)| doc)
}

/// Parses JSON, performs explicit `1.1 -> 1.2` migration if needed, and returns its `MigrationReport`.
pub fn parse_json_with_report(
    input: &str,
) -> Result<(ArchitectureDocument, MigrationReport), SchemaError> {
    parse_json_with_limits(input, DocumentLimits::default())
}

/// Parses JSON enforcing custom `DocumentLimits` and explicit migration returning a `MigrationReport`.
pub fn parse_json_with_limits(
    input: &str,
    limits: DocumentLimits,
) -> Result<(ArchitectureDocument, MigrationReport), SchemaError> {
    enforce_input_size(input.len(), limits)?;
    let raw: RawDocumentInput = serde_json::from_str(input).map_err(|err| SchemaError::Parse {
        code: error_codes::PARSE_JSON_FAILED,
        message: err.to_string(),
    })?;
    normalize_and_migrate(raw, limits, true)
}

/// Parses YAML and runs full domain/schema validation.
/// Returns `Err(SchemaError::ValidationFailed)` if blocking errors are found; warnings are preserved in `ValidationReport`.
pub fn parse_and_validate_yaml(
    input: &str,
) -> Result<(ArchitectureDocument, ValidationReport), SchemaError> {
    let doc = parse_yaml(input)?;
    let report = validate_document(&doc);
    if report.has_errors() {
        return Err(SchemaError::ValidationFailed { report });
    }
    Ok((doc, report))
}

/// Parses JSON and runs full domain/schema validation.
pub fn parse_and_validate_json(
    input: &str,
) -> Result<(ArchitectureDocument, ValidationReport), SchemaError> {
    let doc = parse_json(input)?;
    let report = validate_document(&doc);
    if report.has_errors() {
        return Err(SchemaError::ValidationFailed { report });
    }
    Ok((doc, report))
}
