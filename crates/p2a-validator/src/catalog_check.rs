use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::{NodeKind, ValidationIssue, ValidationReport};

use crate::codes::validator_codes;
use crate::context::PageContext;
use crate::ValidatorOptions;

/// Layer 2: validates `catalog_ref` resolution against `CatalogRegistry` and reports
/// unknown curated rules as non-blocking fallback warnings.
pub fn validate_catalog_refs(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    options: ValidatorOptions,
    report: &mut ValidationReport,
) {
    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        let node_path = format!("{page_path}.topology.nodes[{idx}]");

        match &node.catalog_ref {
            Some(cref) => {
                if cref.catalog_id != "aws-icons" {
                    continue;
                }
                match registry.rule_for(&cref.entry_id) {
                    None => {
                        let suggestions = registry.suggest_similar(&cref.entry_id, 3);
                        let hint = if suggestions.is_empty() {
                            String::new()
                        } else {
                            format!(" (did you mean: {}?)", suggestions.join(", "))
                        };
                        report.push(ValidationIssue::error(
                            validator_codes::UNKNOWN_CATALOG_ENTRY,
                            format!("{node_path}.catalog_ref.entry_id"),
                            format!(
                                "unknown AWS catalog entry_id '{}' on node '{}'{}",
                                cref.entry_id, node.id, hint
                            ),
                        ));
                    }
                    Some(ResolvedRule::Fallback(_)) => {
                        report.push(ValidationIssue::warning(
                            validator_codes::UNKNOWN_CURATED_RULE,
                            format!("{node_path}.catalog_ref.entry_id"),
                            format!(
                                "catalog entry '{}' on node '{}' has no curated AWS scope rule yet; rendering in fallback mode",
                                cref.entry_id, node.id
                            ),
                        ));
                    }
                    Some(ResolvedRule::Curated(_)) => {}
                }
            }
            None => {
                if ctx.aws_profile_active
                    && node.kind == NodeKind::Service
                    && node.icon_ref.is_none()
                {
                    let path = format!("{node_path}.catalog_ref");
                    let msg = format!(
                        "AWS service node '{}' has neither catalog_ref nor icon_ref",
                        node.id
                    );
                    if options.strict_aws {
                        report.push(ValidationIssue::error(
                            validator_codes::MISSING_CATALOG_REF,
                            path,
                            msg,
                        ));
                    } else {
                        report.push(ValidationIssue::warning(
                            validator_codes::MISSING_CATALOG_REF,
                            path,
                            msg,
                        ));
                    }
                }
            }
        }
    }
}
