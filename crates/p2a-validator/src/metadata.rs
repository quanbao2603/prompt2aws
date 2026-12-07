use p2a_schema::{ValidationIssue, ValidationReport};

use crate::codes::validator_codes;
use crate::context::PageContext;

/// Checks `metadata["description"]` on containers and nodes without mutating or coercing values.
/// Emits a non-blocking `Severity::Warning` when `metadata["description"]` is not a JSON string.
pub fn validate_metadata(ctx: &PageContext<'_>, page_path: &str, report: &mut ValidationReport) {
    for (idx, container) in ctx.page.topology.containers.iter().enumerate() {
        if let Some(val) = container.metadata.get("description") {
            if !val.is_string() {
                report.push(ValidationIssue::warning(
                    validator_codes::NON_STRING_DESCRIPTION_METADATA,
                    format!("{page_path}.topology.containers[{idx}].metadata.description"),
                    format!(
                        "container '{}' metadata['description'] must be a JSON string; leaving value unchanged",
                        container.id
                    ),
                ));
            }
        }
    }

    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        if let Some(val) = node.metadata.get("description") {
            if !val.is_string() {
                report.push(ValidationIssue::warning(
                    validator_codes::NON_STRING_DESCRIPTION_METADATA,
                    format!("{page_path}.topology.nodes[{idx}].metadata.description"),
                    format!(
                        "node '{}' metadata['description'] must be a JSON string; leaving value unchanged",
                        node.id
                    ),
                ));
            }
        }
    }
}
