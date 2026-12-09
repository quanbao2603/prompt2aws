use std::collections::HashSet;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{
    ContainerKind, Edge, EdgeDirection, Node, NodeKind, ValidationIssue, ValidationReport,
};

use crate::codes::validator_codes;
use crate::context::PageContext;
use crate::quality_checks;

const FALLBACK_DATABASE_ENTRY_IDS: &[&str] = &[
    "service:databases:amazon-rds",
    "service:databases:amazon-aurora",
    "service:databases:amazon-neptune",
    "service:databases:amazon-elasticache",
    "service:databases:amazon-documentdb",
    "service:analytics:amazon-redshift",
];

const FALLBACK_EGRESS_GATEWAY_ENTRY_IDS: &[&str] = &[
    "resource:networking-content-delivery:amazon-vpc-nat-gateway",
    "resource:networking-content-delivery:amazon-vpc-endpoints",
];

/// Layer 4 (shared): Emits non-blocking diagram-quality warnings that apply across both
/// logical and AWS pages (`VALIDATOR_BP_EMPTY_CONTAINER`, `VALIDATOR_BP_VERBOSE_*`,
/// `VALIDATOR_BP_DUPLICATE_ACTOR_LABEL`, `VALIDATOR_BP_MIXED_EXTERNAL_CONTAINER`,
/// `VALIDATOR_BP_ORCHESTRATOR_MISSING_EVIDENCE_READ`, `VALIDATOR_DESCRIPTION_PRESERVATION_LIMIT`).
pub fn validate_shared_best_practices(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    quality_checks::validate_shared_quality_checks(ctx, page_path, report);
}

/// Layer 4 (AWS): Emits non-blocking AWS best-practice warnings (never blocking errors)
/// using static fallback identifiers when no `CatalogRegistry` is supplied.
pub fn validate_best_practices(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    validate_best_practices_inner(ctx, page_path, None, report);
}

/// Layer 4 (AWS): Emits non-blocking AWS best-practice warnings consulting `registry` semantic tags
/// (`"database"`, `"private-egress"`) and curated `Regional` boundary rules as the canonical source of truth.
pub fn validate_best_practices_with_registry(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    report: &mut ValidationReport,
) {
    validate_best_practices_inner(ctx, page_path, Some(registry), report);
}

fn validate_best_practices_inner(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: Option<&CatalogRegistry>,
    report: &mut ValidationReport,
) {
    check_public_databases(ctx, page_path, registry, report);
    check_private_subnet_egress(ctx, page_path, registry, report);
    check_isolated_nodes(ctx, page_path, report);
    check_cw_logs_to_alarm_edges(ctx, page_path, report);
    check_plural_iam_single_target(ctx, page_path, report);
    if let Some(reg) = registry {
        quality_checks::validate_orphan_aws_nodes(ctx, page_path, reg, report);
        quality_checks::check_global_services_inside_region(ctx, page_path, reg, report);
    }
}

fn is_database_node(node: &Node, registry: Option<&CatalogRegistry>) -> bool {
    if node.kind == NodeKind::Database {
        return true;
    }
    let Some(cref) = node.catalog_ref.as_ref() else {
        return false;
    };
    if let Some(reg) = registry {
        if reg.has_semantic_tag(&cref.entry_id, "database") {
            return true;
        }
        if reg.curated_rule(&cref.entry_id).is_some() {
            return false;
        }
    }
    FALLBACK_DATABASE_ENTRY_IDS.contains(&cref.entry_id.as_str())
}

fn is_private_egress_node(node: &Node, registry: Option<&CatalogRegistry>) -> bool {
    let Some(cref) = node.catalog_ref.as_ref() else {
        return false;
    };
    if let Some(reg) = registry {
        if reg.has_semantic_tag(&cref.entry_id, "private-egress") {
            return true;
        }
        if reg.curated_rule(&cref.entry_id).is_some() {
            return false;
        }
    }
    FALLBACK_EGRESS_GATEWAY_ENTRY_IDS.contains(&cref.entry_id.as_str())
}

fn check_public_databases(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: Option<&CatalogRegistry>,
    report: &mut ValidationReport,
) {
    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        if is_database_node(node, registry)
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

fn check_private_subnet_egress(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: Option<&CatalogRegistry>,
    report: &mut ValidationReport,
) {
    // Track which VPCs already include a NAT Gateway or VPC Endpoint.
    let mut vpcs_with_egress: HashSet<&str> = HashSet::new();
    for node in &ctx.page.topology.nodes {
        if is_private_egress_node(node, registry) {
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

fn check_isolated_nodes(ctx: &PageContext<'_>, page_path: &str, report: &mut ValidationReport) {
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

fn node_lower_fields(node: &Node) -> (String, String, String, String) {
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

fn has_ascii_token(text: &str, targets: &[&str]) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| targets.contains(&tok))
}

fn is_eventbridge_node(label: &str, sub: &str, slug: &str, entry_id: &str) -> bool {
    slug.contains("eventbridge")
        || entry_id.contains("eventbridge")
        || label.contains("eventbridge")
        || sub.contains("eventbridge")
}

fn has_logs_keyword(text: &str) -> bool {
    has_ascii_token(text, &["log", "logs"])
        || text.contains("log group")
        || text.contains("log-group")
        || text.contains("log_group")
}

/// Heuristic check (`CloudWatch Logs` and `CloudWatch Metric Alarm` share slug `amazon-cloudwatch`).
fn is_cw_logs_node(node: &Node) -> bool {
    let (label, sub, slug, entry_id) = node_lower_fields(node);
    if is_eventbridge_node(&label, &sub, &slug, &entry_id)
        || label.contains("alarm")
        || sub.contains("alarm")
        || slug.contains("alarm")
        || entry_id.contains("alarm")
    {
        return false;
    }
    if node.catalog_ref.is_some() {
        let is_cw_catalog = slug.contains("cloudwatch")
            || entry_id.contains("cloudwatch")
            || has_logs_keyword(&slug)
            || has_logs_keyword(&entry_id);
        if !is_cw_catalog {
            return false;
        }
    } else if !label.contains("cloudwatch") && !has_logs_keyword(&label) {
        return false;
    }
    has_logs_keyword(&slug)
        || has_logs_keyword(&entry_id)
        || has_logs_keyword(&label)
        || has_logs_keyword(&sub)
}

/// Heuristic check excluding EventBridge rules whose subtitle may mention `"Alarm"`.
fn is_cw_alarm_node(node: &Node) -> bool {
    let (label, sub, slug, entry_id) = node_lower_fields(node);
    if is_eventbridge_node(&label, &sub, &slug, &entry_id) {
        return false;
    }
    if node.catalog_ref.is_some()
        && !slug.contains("cloudwatch")
        && !entry_id.contains("cloudwatch")
        && !slug.contains("alarm")
        && !entry_id.contains("alarm")
    {
        return false;
    }
    label.contains("alarm")
        || sub.contains("alarm")
        || slug.contains("alarm")
        || entry_id.contains("alarm")
}

fn edge_mentions_log_filter(edge: &Edge) -> bool {
    const FILTER_PHRASES: &[&str] = &["metric filter", "subscription filter", "log filter"];
    let matches = |text: &str| {
        let lower = text.to_ascii_lowercase();
        FILTER_PHRASES.iter().any(|p| lower.contains(p))
    };
    edge.label.as_deref().is_some_and(matches) || edge.description.as_deref().is_some_and(matches)
}

fn check_cw_logs_to_alarm_edges(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    for (idx, edge) in ctx.page.topology.edges.iter().enumerate() {
        let (Some(src), Some(dst)) = (
            ctx.nodes.get(edge.from.as_str()),
            ctx.nodes.get(edge.to.as_str()),
        ) else {
            continue;
        };
        let connects_logs_to_alarm = (is_cw_logs_node(src) && is_cw_alarm_node(dst))
            || (edge.direction == EdgeDirection::Bidirectional
                && is_cw_logs_node(dst)
                && is_cw_alarm_node(src));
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

fn is_iam_node(node: &Node) -> bool {
    let (label, _, slug, entry_id) = node_lower_fields(node);
    has_ascii_token(&label, &["iam"])
        || label.contains("iam role")
        || slug.contains("iam")
        || slug.contains("identity-and-access-management")
        || entry_id.contains("iam")
        || entry_id.contains("identity-and-access-management")
}

fn is_compute_service_node(node: &Node) -> bool {
    if node.kind != NodeKind::Service || is_iam_node(node) {
        return false;
    }
    let (label, _, slug, entry_id) = node_lower_fields(node);
    if node.catalog_ref.is_some() {
        if slug.contains("auto-scaling") || entry_id.contains("auto-scaling") {
            return false;
        }
        return has_ascii_token(&slug, &["lambda", "ecs", "ec2", "fargate"])
            || slug.contains("elastic-container-service")
            || has_ascii_token(&entry_id, &["lambda", "ecs", "ec2", "fargate"])
            || entry_id.contains("elastic-container-service");
    }
    if has_logs_keyword(&label) || label.contains("alarm") {
        return false;
    }
    has_ascii_token(&label, &["lambda", "ecs", "ec2", "fargate"])
        || label.contains("elastic container service")
}

fn check_plural_iam_single_target(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    let compute_ids: HashSet<&str> = ctx
        .page
        .topology
        .nodes
        .iter()
        .filter(|n| is_compute_service_node(n))
        .map(|n| n.id.as_str())
        .collect();
    if compute_ids.len() < 2 {
        return;
    }

    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        if !is_iam_node(node) || !node.label.to_ascii_lowercase().contains("roles") {
            continue;
        }
        let mut touched_compute: HashSet<&str> = HashSet::new();
        for edge in &ctx.page.topology.edges {
            if edge.from == node.id && compute_ids.contains(edge.to.as_str()) {
                touched_compute.insert(edge.to.as_str());
            } else if edge.to == node.id && compute_ids.contains(edge.from.as_str()) {
                touched_compute.insert(edge.from.as_str());
            }
        }
        if touched_compute.len() == 1 {
            if let Some(&only_target) = touched_compute.iter().next() {
                report.push(ValidationIssue::warning(
                    validator_codes::BP_PLURAL_IAM_SINGLE_TARGET,
                    format!("{page_path}.topology.nodes[{idx}]"),
                    format!(
                        "IAM node '{}' ('{}') has a plural label but connects to only 1 compute node ('{}') while {} compute nodes exist on this page; connect all workloads using these roles or split into per-service least-privilege roles",
                        node.id,
                        node.label,
                        only_target,
                        compute_ids.len()
                    ),
                ));
            }
        }
    }
}
