use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::{
    is_aws_catalog_id, is_legacy_aws_catalog_id, NodeKind, ValidationIssue, ValidationReport,
    AWS_CATALOG_ID,
};

use crate::codes::validator_codes;
use crate::context::PageContext;

/// Layer 2: Validates every `node.catalog_ref` against `CatalogRegistry`, surfaces `unknown_rule`
/// warnings for fallback entries, and flags missing catalog references on AWS service nodes.
pub fn validate_catalog_refs(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    aws_active: bool,
    strict_aws: bool,
    report: &mut ValidationReport,
) {
    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        let node_path = format!("{page_path}.topology.nodes[{idx}]");

        if let Some(cref) = &node.catalog_ref {
            // Only validate against the AWS catalog registry when catalog_id matches canonical
            // `AWS_CATALOG_ID` or a recognized legacy AWS catalog alias.
            if !is_aws_catalog_id(&cref.catalog_id) {
                continue;
            }

            if is_legacy_aws_catalog_id(&cref.catalog_id) {
                report.push(ValidationIssue::warning(
                    validator_codes::LEGACY_CATALOG_ID,
                    format!("{node_path}.catalog_ref.catalog_id"),
                    format!(
                        "node '{}' uses legacy catalog_id '{}'; migrate to canonical '{}'",
                        node.id, cref.catalog_id, AWS_CATALOG_ID
                    ),
                ));
            }

            if registry.get(&cref.entry_id).is_none() {
                let suggestions = registry.suggest_similar(&cref.entry_id, 3);
                let hint = if suggestions.is_empty() {
                    String::new()
                } else {
                    format!("; did you mean: {}", suggestions.join(", "))
                };
                report.push(ValidationIssue::error(
                    validator_codes::UNKNOWN_CATALOG_ENTRY,
                    format!("{node_path}.catalog_ref.entry_id"),
                    format!(
                        "catalog entry '{}' for node '{}' not found in catalog '{}'{}",
                        cref.entry_id, node.id, cref.catalog_id, hint
                    ),
                ));
                continue;
            }

            if let ResolvedRule::Fallback(fb) = registry.rule_for(&cref.entry_id) {
                report.push(ValidationIssue::warning(
                    validator_codes::UNKNOWN_CURATED_RULE,
                    format!("{node_path}.catalog_ref.entry_id"),
                    format!(
                        "catalog entry '{}' has no curated rule yet ({}); rendering allowed in fallback mode",
                        cref.entry_id, fb.reason
                    ),
                ));
            }
        } else if aws_active && node.kind == NodeKind::Service && node.icon_ref.is_none() {
            let msg = format!(
                "service node '{}' on AWS page has no catalog_ref or icon_ref",
                node.id
            );
            if strict_aws {
                report.push(ValidationIssue::error(
                    validator_codes::MISSING_CATALOG_REF,
                    format!("{node_path}.catalog_ref"),
                    msg,
                ));
            } else {
                report.push(ValidationIssue::warning(
                    validator_codes::MISSING_CATALOG_REF,
                    format!("{node_path}.catalog_ref"),
                    msg,
                ));
            }
        }
    }
}
