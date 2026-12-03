use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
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
use crate::{CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION};

/// Resource ceilings enforced when parsing/validating untrusted architecture documents (Refactor R3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentLimits {
    pub max_bytes: usize,
    pub max_pages: usize,
    pub max_containers_per_page: usize,
    pub max_nodes_per_page: usize,
    pub max_edges_per_page: usize,
    pub max_nesting_depth: usize,
    pub max_extensions: usize,
    pub max_opaque_xml_bytes: usize,
}

impl Default for DocumentLimits {
    fn default() -> Self {
        Self {
            max_bytes: 4 * 1024 * 1024,
            max_pages: 32,
            max_containers_per_page: 500,
            max_nodes_per_page: 2_000,
            max_edges_per_page: 5_000,
            max_nesting_depth: 16,
            max_extensions: 64,
            max_opaque_xml_bytes: 2 * 1024 * 1024,
        }
    }
}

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

/// Parses a YAML string into a normalized `ArchitectureDocument` (without silently mutating `spec_revision`).
/// Rejects future `schema_version`, unsupported future `spec_revision`, and limit violations.
pub fn parse_yaml(input: &str) -> Result<ArchitectureDocument, SchemaError> {
    enforce_input_size(input.len(), DocumentLimits::default())?;
    let raw: RawDocumentInput =
        serde_yaml_ng::from_str(input).map_err(|err| SchemaError::Parse {
            code: error_codes::PARSE_YAML_FAILED,
            message: err.to_string(),
        })?;
    normalize_and_migrate(raw, DocumentLimits::default(), false).map(|(doc, _)| doc)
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
    let raw: RawDocumentInput =
        serde_yaml_ng::from_str(input).map_err(|err| SchemaError::Parse {
            code: error_codes::PARSE_YAML_FAILED,
            message: err.to_string(),
        })?;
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

/// Verifies structural resource limits (`DocumentLimits`) against an `ArchitectureDocument`.
pub fn check_document_limits(
    doc: &ArchitectureDocument,
    limits: DocumentLimits,
) -> Result<(), SchemaError> {
    let mut report = ValidationReport::default();

    if doc.extensions.len() > limits.max_extensions {
        report.push(ValidationIssue::error(
            error_codes::DOCUMENT_LIMIT_EXCEEDED,
            "extensions",
            format!(
                "extensions count {} exceeds limit {}",
                doc.extensions.len(),
                limits.max_extensions
            ),
        ));
    }

    if doc.pages.len() > limits.max_pages {
        report.push(ValidationIssue::error(
            error_codes::DOCUMENT_LIMIT_EXCEEDED,
            "pages",
            format!(
                "pages count {} exceeds limit {}",
                doc.pages.len(),
                limits.max_pages
            ),
        ));
    }

    for (idx, page) in doc.pages.iter().enumerate() {
        let base = format!("pages[{idx}]");
        if page.topology.containers.len() > limits.max_containers_per_page {
            report.push(ValidationIssue::error(
                error_codes::DOCUMENT_LIMIT_EXCEEDED,
                format!("{base}.topology.containers"),
                format!(
                    "containers count {} exceeds limit {}",
                    page.topology.containers.len(),
                    limits.max_containers_per_page
                ),
            ));
        }
        if page.topology.nodes.len() > limits.max_nodes_per_page {
            report.push(ValidationIssue::error(
                error_codes::DOCUMENT_LIMIT_EXCEEDED,
                format!("{base}.topology.nodes"),
                format!(
                    "nodes count {} exceeds limit {}",
                    page.topology.nodes.len(),
                    limits.max_nodes_per_page
                ),
            ));
        }
        if page.topology.edges.len() > limits.max_edges_per_page {
            report.push(ValidationIssue::error(
                error_codes::DOCUMENT_LIMIT_EXCEEDED,
                format!("{base}.topology.edges"),
                format!(
                    "edges count {} exceeds limit {}",
                    page.topology.edges.len(),
                    limits.max_edges_per_page
                ),
            ));
        }

        // Check container nesting depth without looping forever on cycles.
        let parent_map: HashMap<&str, Option<&str>> = page
            .topology
            .containers
            .iter()
            .map(|c| (c.id.as_str(), c.parent.as_deref()))
            .collect();
        for c in &page.topology.containers {
            let mut depth = 1usize;
            let mut cur = c.parent.as_deref();
            let mut hops = 0usize;
            while let Some(pid) = cur {
                hops += 1;
                depth += 1;
                if depth > limits.max_nesting_depth {
                    report.push(ValidationIssue::error(
                        error_codes::NESTING_DEPTH_EXCEEDED,
                        format!("{base}.topology.containers.{}", c.id),
                        format!(
                            "container '{}' exceeds max nesting depth {}",
                            c.id, limits.max_nesting_depth
                        ),
                    ));
                    break;
                }
                if hops > parent_map.len() {
                    break;
                }
                cur = parent_map.get(pid).copied().flatten();
            }
        }

        if let Some(drawio) = page.projections.drawio.as_ref() {
            let opaque_bytes: usize = drawio
                .opaque_cells
                .iter()
                .map(|c| c.raw_xml.len())
                .sum::<usize>()
                .saturating_add(
                    drawio
                        .opaque_pages
                        .iter()
                        .map(|p| p.raw_payload.as_ref().map_or(0, String::len))
                        .sum::<usize>(),
                );
            if opaque_bytes > limits.max_opaque_xml_bytes {
                report.push(ValidationIssue::error(
                    error_codes::DOCUMENT_LIMIT_EXCEEDED,
                    format!("{base}.projections.drawio"),
                    format!(
                        "opaque Draw.io XML size {} bytes exceeds limit {}",
                        opaque_bytes, limits.max_opaque_xml_bytes
                    ),
                ));
            }
        }
    }

    if report.has_errors() {
        return Err(SchemaError::ValidationFailed { report });
    }
    Ok(())
}

fn enforce_input_size(byte_len: usize, limits: DocumentLimits) -> Result<(), SchemaError> {
    if byte_len > limits.max_bytes {
        let mut report = ValidationReport::default();
        report.push(ValidationIssue::error(
            error_codes::DOCUMENT_LIMIT_EXCEEDED,
            "$",
            format!(
                "document payload {} bytes exceeds max_bytes limit {}",
                byte_len, limits.max_bytes
            ),
        ));
        return Err(SchemaError::ValidationFailed { report });
    }
    Ok(())
}

/// Parses a `major.minor` spec revision pair for strict compatibility comparison.
fn parse_spec_revision_tuple(rev: &str) -> Option<(u32, u32)> {
    let trimmed = rev.trim();
    let (maj, min) = trimmed.split_once('.')?;
    Some((maj.parse().ok()?, min.parse().ok()?))
}

/// Explicit deterministic migration and shorthand normalization step.
fn normalize_and_migrate(
    raw: RawDocumentInput,
    limits: DocumentLimits,
    upgrade_spec_revision: bool,
) -> Result<(ArchitectureDocument, MigrationReport), SchemaError> {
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

    let source_spec_revision = raw.spec_revision.clone();
    let mut changed_fields: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut migrated = false;

    // Enforce spec_revision compatibility matrix: accept 1.0 / 1.1 / 1.2, reject future > 1.2.
    let target_spec_revision = match parse_spec_revision_tuple(&raw.spec_revision) {
        Some((1, 2)) => CURRENT_SPEC_REVISION.to_string(),
        Some((1, minor)) if minor < 2 => {
            if upgrade_spec_revision {
                migrated = true;
                changed_fields.push(format!(
                    "spec_revision: '{}' -> '{CURRENT_SPEC_REVISION}'",
                    raw.spec_revision
                ));
                warnings.push(format!(
                    "migrated spec_revision '{}' to '{CURRENT_SPEC_REVISION}' preserving extensions and opaque projections",
                    raw.spec_revision
                ));
                CURRENT_SPEC_REVISION.to_string()
            } else {
                raw.spec_revision.clone()
            }
        }
        Some((maj, min)) if maj > 1 || (maj == 1 && min > 2) => {
            let mut report = ValidationReport::default();
            report.push(ValidationIssue::error(
                error_codes::UNSUPPORTED_FUTURE_SPEC_REVISION,
                "spec_revision",
                format!(
                    "unsupported future spec_revision '{}' (max supported: '{CURRENT_SPEC_REVISION}')",
                    raw.spec_revision
                ),
            ));
            return Err(SchemaError::ValidationFailed { report });
        }
        _ => {
            let mut report = ValidationReport::default();
            report.push(ValidationIssue::error(
                error_codes::UNSUPPORTED_FUTURE_SPEC_REVISION,
                "spec_revision",
                format!(
                    "unrecognized spec_revision '{}' (expected '1.1' or '{CURRENT_SPEC_REVISION}')",
                    raw.spec_revision
                ),
            ));
            return Err(SchemaError::ValidationFailed { report });
        }
    };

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
        (None, Some(topology)) => {
            changed_fields.push("shorthand single-page -> canonical pages[0]".to_string());
            vec![ArchitecturePage {
                id: "page_main".to_string(),
                name: raw.meta.title.clone(),
                direction: raw.direction,
                profiles: raw.page_profiles,
                topology,
                layout_overrides: raw.layout_overrides.unwrap_or_default(),
                projections: raw.projections.unwrap_or_default(),
            }]
        }
        (None, None) => Vec::new(),
    };

    let preserved_opaque_pages: usize = pages
        .iter()
        .filter_map(|p| p.projections.drawio.as_ref())
        .map(|d| d.opaque_pages.len() + d.opaque_cells.len())
        .sum();
    let preserved_extensions = raw.extensions.len();

    let doc = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: target_spec_revision.clone(),
        document_revision: raw.document_revision,
        meta: raw.meta,
        pages,
        profiles: raw.profiles,
        extensions: raw.extensions,
    };

    check_document_limits(&doc, limits)?;

    let migration_report = MigrationReport {
        source_schema_version: raw.schema_version,
        source_spec_revision,
        target_schema_version: CURRENT_SCHEMA_VERSION,
        target_spec_revision,
        migrated,
        changed_fields,
        warnings,
        preserved_opaque_pages,
        preserved_extensions,
    };

    Ok((doc, migration_report))
}
