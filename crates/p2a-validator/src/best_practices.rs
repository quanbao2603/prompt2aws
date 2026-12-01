use std::collections::HashSet;

use p2a_schema::{ContainerKind, NodeKind, ValidationIssue, ValidationReport};

use crate::codes::validator_codes;
use crate::context::PageContext;

const DATABASE_ENTRY_IDS: &[&str] = &[
    "service:databases:amazon-rds",
    "service:databases:amazon-aurora",
    "service:databases:amazon-neptune",
    "service:databases:amazon-elasticache",
    "service:databases:amazon-documentdb",
    "service:analytics:amazon-redshift",
];

const OUTBOUND_GATEWAY_ENTRY_IDS: &[&str] = &[
    "resource:networking-content-delivery:amazon-vpc-nat-gateway",
    "resource:networking-content-delivery:amazon-vpc-endpoints",
];

/// Layer 4: Non-blocking AWS architecture best-practice warnings.
pub fn validate_best_practices(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    if !ctx.aws_profile_active {
        return;
    }

    check_public_databases(ctx, page_path, report);
    check_private_subnet_outbound(ctx, page_path, report);
    check_isolated_nodes(ctx, page_path, report);
}

fn check_public_databases(ctx: &PageContext<'_>, page_path: &str, report: &mut ValidationReport) {
    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        let is_db = node
            .catalog_ref
            .as_ref()
            .is_some_and(|c| DATABASE_ENTRY_IDS.contains(&c.entry_id.as_str()))
            || node.kind == NodeKind::Database;
        if !is_db {
            continue;
        }
        if ctx.is_inside_container_kind(node.parent.as_deref(), &ContainerKind::PublicSubnet) {
            report.push(ValidationIssue::warning(
                validator_codes::BP_PUBLIC_DATABASE,
                format!("{page_path}.topology.nodes[{idx}].parent"),
                format!(
                    "database node '{}' is placed in a public_subnet; consider moving it into a private_subnet",
                    node.id
                ),
            ));
        }
    }
}

fn check_private_subnet_outbound(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    // Collect VPCs that contain at least one NAT Gateway or VPC Endpoint.
    let mut vpcs_with_egress = HashSet::new();
    for node in &ctx.page.topology.nodes {
        let is_egress_gateway = node
            .catalog_ref
            .as_ref()
            .is_some_and(|c| OUTBOUND_GATEWAY_ENTRY_IDS.contains(&c.entry_id.as_str()));
        if is_egress_gateway {
            if let Some(vpc_id) = ctx.enclosing_vpc_id(node.parent.as_deref()) {
                vpcs_with_egress.insert(vpc_id);
            }
        }
    }

    let mut warned_vpcs = HashSet::new();
    for (idx, edge) in ctx.page.topology.edges.iter().enumerate() {
        let Some(src_node) = ctx.nodes.get(edge.from.as_str()) else {
            continue;
        };
        if !ctx.is_inside_container_kind(src_node.parent.as_deref(), &ContainerKind::PrivateSubnet)
        {
            continue;
        }
        let Some(src_vpc) = ctx.enclosing_vpc_id(src_node.parent.as_deref()) else {
            continue;
        };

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

        if target_vpc != Some(src_vpc)
            && !vpcs_with_egress.contains(src_vpc)
            && warned_vpcs.insert(src_vpc)
        {
            report.push(ValidationIssue::warning(
                validator_codes::BP_MISSING_NAT_OR_ENDPOINT,
                format!("{page_path}.topology.edges[{idx}]"),
                format!(
                    "private_subnet node '{}' communicates outside VPC '{}' (to '{}') without a modeled NAT Gateway or VPC Endpoint",
                    src_node.id, src_vpc, edge.to
                ),
            ));
        }
    }
}

fn check_isolated_nodes(ctx: &PageContext<'_>, page_path: &str, report: &mut ValidationReport) {
    if ctx.page.topology.nodes.len() <= 1 {
        return;
    }

    let mut connected = HashSet::new();
    for edge in &ctx.page.topology.edges {
        connected.insert(edge.from.as_str());
        connected.insert(edge.to.as_str());
    }

    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        if node.kind == NodeKind::Service && !connected.contains(node.id.as_str()) {
            report.push(ValidationIssue::warning(
                validator_codes::BP_ISOLATED_NODE,
                format!("{page_path}.topology.nodes[{idx}]"),
                format!("service node '{}' has no connected edges", node.id),
            ));
        }
    }
}
