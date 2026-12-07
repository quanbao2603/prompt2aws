//! Runtime schema, structural graph, layout override, and hygiene validation.

pub mod page;
pub mod rules;

use std::collections::HashSet;

use crate::error::{error_codes, ValidationIssue, ValidationReport};
use crate::migration::limits::MAX_DOCUMENT_DESCRIPTION_BYTES;
use crate::model::ArchitectureDocument;
use crate::CURRENT_SCHEMA_VERSION;

pub use rules::is_valid_stable_id;

/// Runs runtime schema and domain invariant validation on an `ArchitectureDocument`.
/// Does not silently mutate the document.
pub fn validate_document(doc: &ArchitectureDocument) -> ValidationReport {
    let mut report = ValidationReport::default();

    validate_schema_version(doc.schema_version, &mut report);

    if !is_valid_stable_id(&doc.meta.id) {
        report.push(ValidationIssue::error(
            error_codes::INVALID_ID,
            "meta.id",
            format!("invalid stable id '{}'", doc.meta.id),
        ));
    }

    for (key, value) in &doc.extensions {
        let path = format!("extensions.{key}");
        if !key.starts_with("x-") || key.len() <= 2 {
            report.push(ValidationIssue::error(
                error_codes::INVALID_EXTENSION_NAMESPACE,
                &path,
                format!("extension key '{key}' must use 'x-<owner>' namespace"),
            ));
        }
        rules::check_hygiene_key_and_value(key, value, &path, &mut report);
    }

    if let Some(iac) = &doc.profiles.iac {
        rules::check_hygiene_map(&iac.variables, "profiles.iac.variables", &mut report);
    }

    if doc.pages.is_empty() {
        report.push(ValidationIssue::error(
            error_codes::EMPTY_PAGES,
            "pages",
            "document must contain at least one page",
        ));
        return report;
    }

    let mut page_ids = HashSet::new();
    let mut total_edge_description_bytes: usize = 0;
    for (page_idx, page_item) in doc.pages.iter().enumerate() {
        let page_path = format!("pages[{page_idx}]");
        if !is_valid_stable_id(&page_item.id) {
            report.push(ValidationIssue::error(
                error_codes::INVALID_ID,
                format!("{page_path}.id"),
                format!("invalid stable page id '{}'", page_item.id),
            ));
        } else if !page_ids.insert(page_item.id.as_str()) {
            report.push(ValidationIssue::error(
                error_codes::DUPLICATE_ID,
                format!("{page_path}.id"),
                format!("duplicate page id '{}'", page_item.id),
            ));
        }

        for edge in &page_item.topology.edges {
            if let Some(desc) = &edge.description {
                total_edge_description_bytes =
                    total_edge_description_bytes.saturating_add(desc.len());
            }
        }
        page::validate_page(page_item, &page_path, &mut report);
    }

    if total_edge_description_bytes > MAX_DOCUMENT_DESCRIPTION_BYTES {
        report.push(ValidationIssue::error(
            error_codes::DOCUMENT_LIMIT_EXCEEDED,
            "pages",
            format!(
                "total edge description bytes ({total_edge_description_bytes}) exceeds document limit {MAX_DOCUMENT_DESCRIPTION_BYTES}"
            ),
        ));
    }

    report
}

fn validate_schema_version(schema_version: u32, report: &mut ValidationReport) {
    if schema_version == 0 {
        report.push(ValidationIssue::error(
            error_codes::INVALID_SCHEMA_VERSION,
            "schema_version",
            "schema_version must be >= 1",
        ));
    } else if schema_version > CURRENT_SCHEMA_VERSION {
        report.push(ValidationIssue::error(
            error_codes::UNSUPPORTED_FUTURE_VERSION,
            "schema_version",
            format!(
                "unsupported future schema_version {} (max supported: {})",
                schema_version, CURRENT_SCHEMA_VERSION
            ),
        ));
    }
}
