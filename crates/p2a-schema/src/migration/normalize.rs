use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use crate::catalog::{is_legacy_aws_catalog_id, AWS_CATALOG_ID};
use crate::error::{error_codes, SchemaError, ValidationIssue, ValidationReport};
use crate::layout::LayoutOverrides;
use crate::migration::limits::{check_document_limits, DocumentLimits};
use crate::migration::MigrationReport;
use crate::model::{
    default_flow_direction, default_schema_version, default_spec_revision, ArchitectureDocument,
    ArchitecturePage, DocumentMeta, FlowDirection, Topology,
};
use crate::profiles::DocumentProfiles;
use crate::projection::PageProjections;
use crate::{CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION};

/// Raw input envelope supporting both canonical multi-page format and single-page shorthand.
/// Unknown top-level keys are captured so runtime validation can reject reserved unknown fields
/// with structured codes and paths.
#[derive(Debug, Deserialize)]
pub(crate) struct RawDocumentInput {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,

    #[serde(default = "default_spec_revision")]
    pub spec_revision: String,

    #[serde(default)]
    pub document_revision: u64,

    pub meta: DocumentMeta,

    #[serde(default)]
    pub pages: Option<Vec<ArchitecturePage>>,

    // Optional single-page shorthand fields
    #[serde(default)]
    pub topology: Option<Topology>,

    #[serde(default)]
    pub layout_overrides: Option<LayoutOverrides>,

    #[serde(default)]
    pub projections: Option<PageProjections>,

    #[serde(default = "default_flow_direction")]
    pub direction: FlowDirection,

    #[serde(default)]
    pub page_profiles: Vec<String>,

    #[serde(default)]
    pub profiles: DocumentProfiles,

    #[serde(default)]
    pub extensions: BTreeMap<String, Value>,

    #[serde(flatten)]
    pub unknown_top_level: BTreeMap<String, Value>,
}

/// Explicit deterministic migration and shorthand normalization step.
pub(crate) fn normalize_and_migrate(
    raw: RawDocumentInput,
    limits: DocumentLimits,
    upgrade_spec_revision: bool,
) -> Result<(ArchitectureDocument, MigrationReport), SchemaError> {
    validate_raw_schema_version(raw.schema_version)?;

    let source_spec_revision = raw.spec_revision.clone();
    let mut changed_fields: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut migrated = false;

    let target_spec_revision = resolve_target_spec_revision(
        &raw.spec_revision,
        upgrade_spec_revision,
        &mut migrated,
        &mut changed_fields,
        &mut warnings,
    )?;

    reject_unknown_top_level(&raw.unknown_top_level)?;

    let mut meta = raw.meta;
    let mut pages = match (raw.pages, raw.topology) {
        (Some(pages), _) => pages,
        (None, Some(topology)) => {
            changed_fields.push("shorthand single-page -> canonical pages[0]".to_string());
            vec![ArchitecturePage {
                id: "page_main".to_string(),
                name: meta.title.clone(),
                direction: raw.direction,
                profiles: raw.page_profiles,
                topology,
                layout_overrides: raw.layout_overrides.unwrap_or_default(),
                projections: raw.projections.unwrap_or_default(),
            }]
        }
        (None, None) => Vec::new(),
    };

    migrate_legacy_catalog_ids(
        &mut meta,
        &mut pages,
        &mut migrated,
        &mut changed_fields,
        &mut warnings,
    );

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
        meta,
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

fn validate_raw_schema_version(schema_version: u32) -> Result<(), SchemaError> {
    if schema_version == 0 {
        return Err(SchemaError::InvalidSchemaVersion {
            code: error_codes::INVALID_SCHEMA_VERSION,
            found: schema_version,
        });
    }
    if schema_version > CURRENT_SCHEMA_VERSION {
        return Err(SchemaError::UnsupportedFutureVersion {
            code: error_codes::UNSUPPORTED_FUTURE_VERSION,
            found: schema_version,
            max_supported: CURRENT_SCHEMA_VERSION,
        });
    }
    Ok(())
}

/// Parses a `major.minor` spec revision pair for strict compatibility comparison.
fn parse_spec_revision_tuple(rev: &str) -> Option<(u32, u32)> {
    let trimmed = rev.trim();
    let (maj, min) = trimmed.split_once('.')?;
    Some((maj.parse().ok()?, min.parse().ok()?))
}

fn resolve_target_spec_revision(
    spec_revision: &str,
    upgrade_spec_revision: bool,
    migrated: &mut bool,
    changed_fields: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> Result<String, SchemaError> {
    // Enforce spec_revision compatibility matrix: accept 1.0 / 1.1 / 1.2, reject future > 1.2.
    match parse_spec_revision_tuple(spec_revision) {
        Some((1, 2)) => Ok(CURRENT_SPEC_REVISION.to_string()),
        Some((1, minor)) if minor < 2 => {
            if upgrade_spec_revision {
                *migrated = true;
                changed_fields.push(format!(
                    "spec_revision: '{spec_revision}' -> '{CURRENT_SPEC_REVISION}'"
                ));
                warnings.push(format!(
                    "migrated spec_revision '{spec_revision}' to '{CURRENT_SPEC_REVISION}' preserving extensions and opaque projections"
                ));
                Ok(CURRENT_SPEC_REVISION.to_string())
            } else {
                Ok(spec_revision.to_string())
            }
        }
        Some((maj, min)) if maj > 1 || (maj == 1 && min > 2) => {
            let mut report = ValidationReport::default();
            report.push(ValidationIssue::error(
                error_codes::UNSUPPORTED_FUTURE_SPEC_REVISION,
                "spec_revision",
                format!(
                    "unsupported future spec_revision '{spec_revision}' (max supported: '{CURRENT_SPEC_REVISION}')"
                ),
            ));
            Err(SchemaError::ValidationFailed { report })
        }
        _ => {
            let mut report = ValidationReport::default();
            report.push(ValidationIssue::error(
                error_codes::UNSUPPORTED_FUTURE_SPEC_REVISION,
                "spec_revision",
                format!(
                    "unrecognized spec_revision '{spec_revision}' (expected '1.1' or '{CURRENT_SPEC_REVISION}')"
                ),
            ));
            Err(SchemaError::ValidationFailed { report })
        }
    }
}

fn reject_unknown_top_level(
    unknown_top_level: &BTreeMap<String, Value>,
) -> Result<(), SchemaError> {
    if unknown_top_level.is_empty() {
        return Ok(());
    }
    let mut report = ValidationReport::default();
    for key in unknown_top_level.keys() {
        report.push(ValidationIssue::error(
            error_codes::UNKNOWN_RESERVED_FIELD,
            key.clone(),
            format!(
                "unknown top-level field '{key}'; custom fields must live under 'extensions.x-<owner>'"
            ),
        ));
    }
    Err(SchemaError::ValidationFailed { report })
}

/// Normalizes deprecated legacy AWS catalog identifiers (`LEGACY_AWS_CATALOG_IDS`) to
/// canonical `AWS_CATALOG_ID` so older saved YAML/JSON documents upgrade cleanly without
/// silently bypassing Layer 2/3 validation.
fn migrate_legacy_catalog_ids(
    meta: &mut DocumentMeta,
    pages: &mut [ArchitecturePage],
    migrated: &mut bool,
    changed_fields: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    if let Some(meta_cref) = meta.catalog_ref.as_mut() {
        if is_legacy_aws_catalog_id(&meta_cref.catalog_id) {
            let old = std::mem::replace(&mut meta_cref.catalog_id, AWS_CATALOG_ID.to_string());
            *migrated = true;
            changed_fields.push(format!(
                "meta.catalog_ref.catalog_id: '{old}' -> '{AWS_CATALOG_ID}'"
            ));
            warnings.push(format!(
                "migrated legacy meta.catalog_ref.catalog_id '{old}' to canonical '{AWS_CATALOG_ID}'"
            ));
        }
    }

    let mut migrated_node_catalog_refs = 0usize;
    for (page_idx, page) in pages.iter_mut().enumerate() {
        for (node_idx, node) in page.topology.nodes.iter_mut().enumerate() {
            if let Some(cref) = node.catalog_ref.as_mut() {
                if is_legacy_aws_catalog_id(&cref.catalog_id) {
                    let old = std::mem::replace(&mut cref.catalog_id, AWS_CATALOG_ID.to_string());
                    *migrated = true;
                    migrated_node_catalog_refs += 1;
                    changed_fields.push(format!(
                        "pages[{page_idx}].topology.nodes[{node_idx}].catalog_ref.catalog_id: '{old}' -> '{AWS_CATALOG_ID}'"
                    ));
                }
            }
        }
    }
    if migrated_node_catalog_refs > 0 {
        warnings.push(format!(
            "migrated {migrated_node_catalog_refs} legacy node catalog_ref.catalog_id value(s) to canonical '{AWS_CATALOG_ID}'"
        ));
    }
}
