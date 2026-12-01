use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use crate::error::{error_codes, SchemaError, ValidationIssue, ValidationReport};
use crate::layout::LayoutOverrides;
use crate::model::{
    default_flow_direction, default_schema_version, default_spec_revision, ArchitectureDocument,
    ArchitecturePage, DocumentMeta, FlowDirection, Topology,
};
use crate::profiles::DocumentProfiles;
use crate::projection::PageProjections;
use crate::validation::validate_document;
use crate::CURRENT_SCHEMA_VERSION;

/// Raw input envelope supporting both canonical multi-page format and single-page shorthand.
/// Unknown top-level keys are captured so runtime validation can reject reserved unknown fields
/// with structured codes and paths.
#[derive(Debug, Deserialize)]
struct RawDocumentInput {
    #[serde(default = "default_schema_version")]
    schema_version: u32,

    #[serde(default = "default_spec_revision")]
    spec_revision: String,

    #[serde(default)]
    document_revision: u64,

    meta: DocumentMeta,

    #[serde(default)]
    pages: Option<Vec<ArchitecturePage>>,

    // Optional single-page shorthand fields
    #[serde(default)]
    topology: Option<Topology>,

    #[serde(default)]
    layout_overrides: Option<LayoutOverrides>,

    #[serde(default)]
    projections: Option<PageProjections>,

    #[serde(default = "default_flow_direction")]
    direction: FlowDirection,

    #[serde(default)]
    page_profiles: Vec<String>,

    #[serde(default)]
    profiles: DocumentProfiles,

    #[serde(default)]
    extensions: BTreeMap<String, Value>,

    #[serde(flatten)]
    unknown_top_level: BTreeMap<String, Value>,
}

/// Parses a YAML string into a normalized `ArchitectureDocument` (without blocking on warnings).
/// Rejects future `schema_version` and invalid syntax.
pub fn parse_yaml(input: &str) -> Result<ArchitectureDocument, SchemaError> {
    let raw: RawDocumentInput =
        serde_yaml_ng::from_str(input).map_err(|err| SchemaError::Parse {
            code: error_codes::PARSE_YAML_FAILED,
            message: err.to_string(),
        })?;
    normalize_and_migrate(raw)
}

/// Parses a JSON string into a normalized `ArchitectureDocument`.
/// Rejects future `schema_version` and invalid syntax.
pub fn parse_json(input: &str) -> Result<ArchitectureDocument, SchemaError> {
    let raw: RawDocumentInput = serde_json::from_str(input).map_err(|err| SchemaError::Parse {
        code: error_codes::PARSE_JSON_FAILED,
        message: err.to_string(),
    })?;
    normalize_and_migrate(raw)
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

/// Explicit deterministic migration and shorthand normalization step.
fn normalize_and_migrate(raw: RawDocumentInput) -> Result<ArchitectureDocument, SchemaError> {
    if raw.schema_version == 0 {
        return Err(SchemaError::InvalidSchemaVersion {
            code: error_codes::INVALID_SCHEMA_VERSION,
            found: raw.schema_version,
        });
    }
    if raw.schema_version > CURRENT_SCHEMA_VERSION {
        return Err(SchemaError::UnsupportedFutureVersion {
            code: error_codes::UNSUPPORTED_FUTURE_VERSION,
            found: raw.schema_version,
            max_supported: CURRENT_SCHEMA_VERSION,
        });
    }

    if !raw.unknown_top_level.is_empty() {
        let mut report = ValidationReport::default();
        for key in raw.unknown_top_level.keys() {
            report.push(ValidationIssue::error(
                error_codes::UNKNOWN_RESERVED_FIELD,
                key.clone(),
                format!(
                    "unknown top-level field '{key}'; custom fields must live under 'extensions.x-<owner>'"
                ),
            ));
        }
        return Err(SchemaError::ValidationFailed { report });
    }

    let pages = match (raw.pages, raw.topology) {
        (Some(pages), _) => pages,
        (None, Some(topology)) => vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: raw.meta.title.clone(),
            direction: raw.direction,
            profiles: raw.page_profiles,
            topology,
            layout_overrides: raw.layout_overrides.unwrap_or_default(),
            projections: raw.projections.unwrap_or_default(),
        }],
        (None, None) => Vec::new(),
    };

    Ok(ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: raw.spec_revision,
        document_revision: raw.document_revision,
        meta: raw.meta,
        pages,
        profiles: raw.profiles,
        extensions: raw.extensions,
    })
}
