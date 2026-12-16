use std::collections::HashSet;
use std::sync::OnceLock;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{
    ContainerKind, Edge, EdgeDirection, Node, NodeKind, ValidationIssue, ValidationReport,
};

use crate::codes::validator_codes;
use crate::context::PageContext;
use crate::quality_checks;

static BASELINE_CATALOG: OnceLock<Result<CatalogRegistry, String>> = OnceLock::new();

pub(crate) fn baseline_catalog() -> Option<&'static CatalogRegistry> {
    BASELINE_CATALOG
        .get_or_init(|| CatalogRegistry::from_embedded().map_err(|e| format!("{}: {e}", e.code())))
        .as_ref()
        .ok()
}

/// Layer 4 (shared): Emits non-blocking diagram-quality warnings that apply across both
/// logical and AWS pages (`VALIDATOR_BP_EMPTY_CONTAINER`, `VALIDATOR_BP_VERBOSE_*`,
/// `VALIDATOR_BP_DUPLICATE_ACTOR_LABEL`, `VALIDATOR_BP_MIXED_EXTERNAL_CONTAINER`,
/// `VALIDATOR_BP_ORCHESTRATOR_MISSING_EVIDENCE_READ`, `VALIDATOR_DESCRIPTION_PRESERVATION_LIMIT`).
pub fn validate_shared_best_practices(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    if let Some(reg) = baseline_catalog() {
        quality_checks::validate_shared_quality_checks(ctx, page_path, reg, report);
    }
}

/// Layer 4 (shared): Registry-injected entrypoint avoiding embedded catalog fallback.
pub fn validate_shared_best_practices_with_registry(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    report: &mut ValidationReport,
) {
    quality_checks::validate_shared_quality_checks(ctx, page_path, registry, report);
}

/// Layer 4 (AWS): Emits non-blocking AWS best-practice warnings using the baseline embedded catalog.
pub fn validate_best_practices(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    if let Some(reg) = baseline_catalog() {
        validate_best_practices_with_registry(ctx, page_path, reg, report);
    }
}

/// Layer 4 (AWS): Emits non-blocking AWS best-practice warnings consulting `registry` semantic tags
/// (`"database"`, `"private-egress"`) and `AwsServiceDescriptor` classifications as the canonical SSOT.
pub fn validate_best_practices_with_registry(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    report: &mut ValidationReport,
) {
    check_public_databases(ctx, page_path, registry, report);
    check_private_subnet_egress(ctx, page_path, registry, report);
    check_isolated_nodes(ctx, page_path, report);
    check_cw_logs_to_alarm_edges(ctx, page_path, registry, report);
    quality_checks::validate_iam_hygiene(ctx, page_path, registry, report);
    quality_checks::validate_orphan_aws_nodes(ctx, page_path, registry, report);
    quality_checks::check_global_services_inside_region(ctx, page_path, registry, report);
}

pub(crate) fn check_public_databases(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    report: &mut ValidationReport,
) {
    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        if registry.is_database_node(node)
            && ctx.has_ancestor_kind(node.parent.as_deref(), &ContainerKind::PublicSubnet)
        {
            report.push(ValidationIssue::warning(
                validator_codes::BP_PUBLIC_DATABASE,
                format!("{page_path}.topology.nodes[{idx}].parent"),
                format!(
                    "database node '{}' is placed inside a public_subnet; consider moving it to a private_subnet",
                    node.id
                ),
            ));
        }
    }
}

pub(crate) fn check_private_subnet_egress(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    report: &mut ValidationReport,
) {
    // Track which VPCs already include a NAT Gateway or VPC Endpoint.
    let mut vpcs_with_egress: HashSet<&str> = HashSet::new();
    for node in &ctx.page.topology.nodes {
        if registry.is_private_egress_node(node) {
            if let Some(vpc_id) = ctx.enclosing_vpc_id(node.parent.as_deref()) {
                vpcs_with_egress.insert(vpc_id);
            }
        }
    }

    let mut warned_vpcs: HashSet<&str> = HashSet::new();
    for edge in &ctx.page.topology.edges {
        let Some(src_node) = ctx.nodes.get(edge.from.as_str()) else {
            continue;
        };
        if !ctx.has_ancestor_kind(src_node.parent.as_deref(), &ContainerKind::PrivateSubnet) {
            continue;
        }
        let Some(src_vpc) = ctx.enclosing_vpc_id(src_node.parent.as_deref()) else {
            continue;
        };
        if vpcs_with_egress.contains(src_vpc) || warned_vpcs.contains(src_vpc) {
            continue;
        }

        let target_vpc = if let Some(tgt_node) = ctx.nodes.get(edge.to.as_str()) {
            ctx.enclosing_vpc_id(tgt_node.parent.as_deref())
        } else if let Some(tgt_container) = ctx.containers.get(edge.to.as_str()) {
            if tgt_container.kind == ContainerKind::Vpc {
                Some(tgt_container.id.as_str())
            } else {
                ctx.enclosing_vpc_id(tgt_container.parent.as_deref())
            }
        } else {
            None
        };

        if target_vpc != Some(src_vpc) {
            warned_vpcs.insert(src_vpc);
            report.push(ValidationIssue::warning(
                validator_codes::BP_MISSING_NAT_OR_ENDPOINT,
                format!("{page_path}.topology.containers"),
                format!(
                    "VPC '{src_vpc}' has outbound traffic from private_subnet ('{}' -> '{}') without a NAT Gateway or VPC Endpoint",
                    edge.from, edge.to
                ),
            ));
        }
    }
}

pub(crate) fn check_isolated_nodes(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    if ctx.page.topology.nodes.len() <= 1 {
        return;
    }
    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        if node.kind == NodeKind::Service
            && ctx
                .incident_edge_counts
                .get(node.id.as_str())
                .copied()
                .unwrap_or(0)
                == 0
        {
            report.push(ValidationIssue::warning(
                validator_codes::BP_ISOLATED_NODE,
                format!("{page_path}.topology.nodes[{idx}]"),
                format!("service node '{}' has no connected edges", node.id),
            ));
        }
    }
}

pub(crate) fn node_lower_fields(node: &Node) -> (String, String, String, String) {
    let label = node.label.to_ascii_lowercase();
    let sub = node.subtitle.as_deref().unwrap_or("").to_ascii_lowercase();
    let slug = node
        .catalog_ref
        .as_ref()
        .map(|c| c.slug.to_ascii_lowercase())
        .unwrap_or_default();
    let entry_id = node
        .catalog_ref
        .as_ref()
        .map(|c| c.entry_id.to_ascii_lowercase())
        .unwrap_or_default();
    (label, sub, slug, entry_id)
}

pub(crate) fn has_ascii_token(text: &str, targets: &[&str]) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| targets.contains(&tok))
}

fn edge_mentions_log_filter(edge: &Edge) -> bool {
    const FILTER_PHRASES: &[&str] = &["metric filter", "subscription filter", "log filter"];
    let matches = |text: &str| {
        let lower = text.to_ascii_lowercase();
        FILTER_PHRASES.iter().any(|p| lower.contains(p))
    };
    edge.label.as_deref().is_some_and(matches) || edge.description.as_deref().is_some_and(matches)
}

pub(crate) fn check_cw_logs_to_alarm_edges(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    report: &mut ValidationReport,
) {
    for (idx, edge) in ctx.page.topology.edges.iter().enumerate() {
        let (Some(src), Some(dst)) = (
            ctx.nodes.get(edge.from.as_str()),
            ctx.nodes.get(edge.to.as_str()),
        ) else {
            continue;
        };
        let is_logs = |n: &Node| registry.node_has_classification(n, "log_group");
        let is_alarm = |n: &Node| registry.node_has_classification(n, "cw_alarm");
        let connects_logs_to_alarm = (is_logs(src) && is_alarm(dst))
            || (edge.direction == EdgeDirection::Bidirectional && is_logs(dst) && is_alarm(src));
        if connects_logs_to_alarm && !edge_mentions_log_filter(edge) {
            report.push(ValidationIssue::warning(
                validator_codes::BP_CW_LOGS_TO_ALARM_WITHOUT_FILTER,
                format!("{page_path}.topology.edges[{idx}]"),
                format!(
                    "edge '{}' connects CloudWatch Logs ('{}') to CloudWatch Alarm ('{}') without mentioning a metric filter, subscription filter, or log filter; use parallel compute -> Logs and compute -> Alarm (native metrics) or document the filter",
                    edge.id, edge.from, edge.to
                ),
            ));
        }
    }
}
