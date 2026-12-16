//! Operational Excellence pillar (`OPS-*`) deterministic Auto-Fix proposals.

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::patch::TopologyOperation;
use p2a_schema::{
    ArchitectureDocument, ArchitecturePage, CatalogEntryKind, CatalogRef, ContainerKind, Edge,
    EdgeDirection, EdgeRelation, Node, NodeKind, AWS_CATALOG_ID,
};
use serde_json::json;

use crate::autofix::{
    collect_page_entity_ids, merge_node_metadata_op, next_unique_id, AutoFixContext, AutoFixPlan,
};
use crate::error::WellArchitectedError;
use crate::model::{ArchitectureFinding, FindingStatus};
use crate::rules::helpers::{is_compute_caller, is_public_entry, is_valid_log_retention_days};
use crate::rules::operational_excellence::{
    current_log_retention_days, policy_log_retention_target,
};

pub(crate) fn fix_audit_logging_missing(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let page = ctx
        .doc
        .pages
        .iter()
        .find(|p| !p.topology.nodes.is_empty())
        .ok_or_else(|| WellArchitectedError::InvalidInput {
            reason: "document has no nodes to attach centralized CloudWatch audit logging"
                .to_string(),
        })?;

    let mut existing_ids = collect_page_entity_ids(page);
    let log_node_id = next_unique_id("cloudwatch_logs_audit", &mut existing_ids);
    let log_parent = resolve_regional_logging_parent(page);

    let log_node = Node {
        id: log_node_id.clone(),
        kind: NodeKind::Service,
        label: "Amazon CloudWatch Logs".to_string(),
        subtitle: Some("Centralized Audit Logs".to_string()),
        parent: log_parent,
        catalog_ref: Some(CatalogRef {
            catalog_id: AWS_CATALOG_ID.to_string(),
            entry_id: "service:management-tools:amazon-cloudwatch".to_string(),
            kind: CatalogEntryKind::Service,
            category: Some("management-tools".to_string()),
            slug: "amazon-cloudwatch".to_string(),
            asset: Some("icons/services/management-tools/amazon-cloudwatch.svg".to_string()),
            service_entry_id: None,
            aliases: Vec::new(),
            catalog_content_hash: None,
        }),
        icon_ref: None,
        metadata: BTreeMap::from([("retention_days".to_string(), json!(90))]),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: None,
        custom_data: BTreeMap::new(),
    };

    let mut ops = vec![TopologyOperation::AddNode { node: log_node }];
    let primary_source = find_primary_compute_or_entry(page, ctx.catalog);

    if let Some(src) = primary_source {
        let edge_id = next_unique_id("edge_audit_logs", &mut existing_ids);
        ops.push(TopologyOperation::AddEdge {
            edge: Edge {
                id: edge_id,
                from: src.id.clone(),
                to: log_node_id.clone(),
                label: Some("Audit Logs".to_string()),
                description: None,
                direction: EdgeDirection::OneWay,
                relation: Some(EdgeRelation::Monitoring),
                style: None,
                iac_dependency: None,
                simulation_action: None,
            },
        });
    }

    let summary = match primary_source {
        Some(src) => format!(
            "Add Amazon CloudWatch Logs ('{log_node_id}') connected from '{}'",
            src.label
        ),
        None => format!("Add centralized Amazon CloudWatch Logs ('{log_node_id}')"),
    };

    Ok(ctx.build_plan(
        &page.id,
        summary,
        "Adds centralized CloudWatch observability and audit logging in a valid Regional/Account scope.".to_string(),
        ops,
    ))
}

fn resolve_regional_logging_parent(page: &ArchitecturePage) -> Option<String> {
    for preferred in [
        ContainerKind::Region,
        ContainerKind::AwsAccount,
        ContainerKind::AwsCloud,
    ] {
        if let Some(c) = page
            .topology
            .containers
            .iter()
            .find(|c| c.kind == preferred)
        {
            return Some(c.id.clone());
        }
    }
    None
}

fn find_primary_compute_or_entry<'a>(
    page: &'a ArchitecturePage,
    catalog: &CatalogRegistry,
) -> Option<&'a Node> {
    if let Some(compute) = page
        .topology
        .nodes
        .iter()
        .find(|n| is_compute_caller(n, catalog) || catalog.node_has_classification(n, "eks"))
    {
        return Some(compute);
    }

    page.topology.nodes.iter().find(|n| {
        is_public_entry(n, catalog)
            || catalog.node_has_classification(n, "appsync")
            || catalog.node_has_classification(n, "amplify")
    })
}

pub(crate) fn can_fix_log_retention(
    doc: &ArchitectureDocument,
    finding: &ArchitectureFinding,
    node: &Node,
) -> bool {
    if finding.status != FindingStatus::Open {
        return false;
    }
    let Some(target) = policy_log_retention_target(doc, node) else {
        return false;
    };
    if !is_valid_log_retention_days(target) {
        return false;
    }
    current_log_retention_days(node).is_none_or(|cur| target >= cur)
}

pub(crate) fn fix_log_retention(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, node) = ctx.target_node()?;
    let target = policy_log_retention_target(ctx.doc, node).ok_or_else(|| {
        WellArchitectedError::InvalidInput {
            reason: "no user/policy-specified CloudWatch log retention target found; refusing to invent retention".to_string(),
        }
    })?;
    if !is_valid_log_retention_days(target) {
        return Err(WellArchitectedError::InvalidInput {
            reason: format!(
                "retention target {target} days is not a valid AWS CloudWatch retention value"
            ),
        });
    }
    if let Some(current) = current_log_retention_days(node) {
        if target < current {
            return Err(WellArchitectedError::InvalidInput {
                reason: format!(
                    "refusing to shorten log retention from {current} days to {target} days"
                ),
            });
        }
    }

    let mut updates = vec![("retention_in_days", json!(target))];
    if node.metadata.contains_key("retention_days") {
        updates.push(("retention_days", json!(target)));
    }
    if node.metadata.contains_key("RetentionInDays") {
        updates.push(("RetentionInDays", json!(target)));
    }
    let op = merge_node_metadata_op(node, &updates);
    Ok(ctx.build_plan(
        &page.id,
        format!(
            "Set CloudWatch Log Group '{}' retention_in_days = {} days",
            node.label, target
        ),
        "Applies the user/policy-specified valid AWS CloudWatch retention while preserving log group identity and never shortening existing retention.".to_string(),
        vec![op],
    ))
}
