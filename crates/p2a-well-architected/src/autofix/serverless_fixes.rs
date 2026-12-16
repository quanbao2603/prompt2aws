//! Serverless Reliability (`REL-LAMBDA-FAILURE-001`, `REL-EVENTBRIDGE-DELIVERY-001`) Auto-Fix proposals.

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::patch::TopologyOperation;
use p2a_schema::{ArchitectureDocument, ArchitecturePage, Edge, EdgeDirection, EdgeRelation, Node};
use serde_json::{json, Value};

use crate::autofix::{
    collect_page_entity_ids, merge_node_metadata_op, next_unique_id, AutoFixContext, AutoFixPlan,
};
use crate::error::WellArchitectedError;
use crate::model::{ArchitectureFinding, FindingStatus};
use crate::rules::helpers::{meta_str, meta_u64};
use crate::rules::reliability::check_meta_configured;
use crate::rules::reliability::eventbridge::eventbridge_has_known_target;

enum SelectedTarget<'a> {
    ExistingNode {
        node: &'a Node,
        field: &'static str,
        edge_label: &'static str,
    },
    Arn {
        arn: &'a str,
        field: &'static str,
    },
}

fn find_selected_lambda_target<'a>(
    page: &'a ArchitecturePage,
    node: &'a Node,
) -> Option<SelectedTarget<'a>> {
    if let Some(dest_id) = meta_str(
        &node.metadata,
        &[
            "selected_failure_destination_id",
            "selected_on_failure_destination_id",
        ],
    ) {
        if let Some(target) = page.topology.nodes.iter().find(|n| n.id == dest_id) {
            return Some(SelectedTarget::ExistingNode {
                node: target,
                field: "on_failure_destination",
                edge_label: "On-Failure Destination",
            });
        }
    }
    if let Some(dlq_id) = meta_str(&node.metadata, &["selected_dlq_id"]) {
        if let Some(target) = page.topology.nodes.iter().find(|n| n.id == dlq_id) {
            return Some(SelectedTarget::ExistingNode {
                node: target,
                field: "dlq_arn",
                edge_label: "DLQ",
            });
        }
    }
    if let Some(arn) = meta_str(
        &node.metadata,
        &[
            "selected_failure_destination_arn",
            "selected_on_failure_arn",
        ],
    )
    .map(str::trim)
    .filter(|s| !s.is_empty())
    {
        return Some(SelectedTarget::Arn {
            arn,
            field: "on_failure_destination",
        });
    }
    if let Some(arn) = meta_str(&node.metadata, &["selected_dlq_arn"])
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(SelectedTarget::Arn {
            arn,
            field: "dlq_arn",
        });
    }
    None
}

pub(crate) fn can_fix_lambda_failure(
    doc: &ArchitectureDocument,
    finding: &ArchitectureFinding,
    node: &Node,
) -> bool {
    if finding.status != FindingStatus::Open {
        return false;
    }
    doc.pages
        .iter()
        .find(|p| p.topology.nodes.iter().any(|n| n.id == node.id))
        .is_some_and(|page| find_selected_lambda_target(page, node).is_some())
}

pub(crate) fn fix_lambda_failure_handling(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    if ctx.finding.status != FindingStatus::Open {
        return Err(WellArchitectedError::InvalidInput {
            reason: "cannot auto-fix Lambda failure handling when invocation mode is Unknown"
                .to_string(),
        });
    }
    let (page, node) = ctx.target_node()?;
    let selected = find_selected_lambda_target(page, node).ok_or_else(|| {
        WellArchitectedError::InvalidInput {
            reason: "no existing selected failure destination or DLQ specified; refusing to fabricate SQS/SNS".to_string(),
        }
    })?;

    let mut ops = Vec::new();
    let summary = match selected {
        SelectedTarget::ExistingNode {
            node: dest,
            field,
            edge_label,
        } => {
            let dest_ref = dest
                .aws_ref
                .as_ref()
                .and_then(|r| r.arn.as_deref())
                .or_else(|| meta_str(&dest.metadata, &["arn", "queue_arn", "topic_arn"]))
                .unwrap_or(dest.id.as_str());
            ops.push(merge_node_metadata_op(node, &[(field, json!(dest_ref))]));
            let already_connected = page
                .topology
                .edges
                .iter()
                .any(|e| e.from == node.id && e.to == dest.id);
            if !already_connected {
                let mut existing_ids = collect_page_entity_ids(page);
                let edge_id = next_unique_id("edge_lambda_failure", &mut existing_ids);
                ops.push(TopologyOperation::AddEdge {
                    edge: Edge {
                        id: edge_id,
                        from: node.id.clone(),
                        to: dest.id.clone(),
                        label: Some(edge_label.to_string()),
                        description: Some(format!(
                            "Connects async Lambda '{}' to existing {} '{}'",
                            node.label, edge_label, dest.label
                        )),
                        direction: EdgeDirection::OneWay,
                        relation: Some(EdgeRelation::EventTrigger),
                        style: None,
                        iac_dependency: Some(true),
                        simulation_action: None,
                    },
                });
            }
            format!(
                "Connect Lambda '{}' to existing {} '{}'",
                node.label, edge_label, dest.label
            )
        }
        SelectedTarget::Arn { arn, field } => {
            ops.push(merge_node_metadata_op(node, &[(field, json!(arn))]));
            format!("Configure {} '{}' on Lambda '{}'", field, arn, node.label)
        }
    };

    Ok(ctx.build_plan(
        &page.id,
        summary,
        "Attaches an existing selected failure destination or DLQ to asynchronous Lambda without fabricating new SQS/SNS resources.".to_string(),
        ops,
    ))
}

fn find_selected_eventbridge_dlq<'a>(
    page: &'a ArchitecturePage,
    node: &'a Node,
) -> Option<SelectedTarget<'a>> {
    if let Some(dlq_id) = meta_str(
        &node.metadata,
        &["selected_delivery_dlq_id", "selected_dlq_id"],
    ) {
        if let Some(target) = page.topology.nodes.iter().find(|n| n.id == dlq_id) {
            return Some(SelectedTarget::ExistingNode {
                node: target,
                field: "delivery_dlq_arn",
                edge_label: "Delivery DLQ",
            });
        }
    }
    if let Some(arn) = meta_str(
        &node.metadata,
        &["selected_delivery_dlq_arn", "selected_dlq_arn"],
    )
    .map(str::trim)
    .filter(|s| !s.is_empty())
    {
        return Some(SelectedTarget::Arn {
            arn,
            field: "delivery_dlq_arn",
        });
    }
    None
}

fn eventbridge_already_has_dlq(page: &ArchitecturePage, node: &Node) -> bool {
    let meta_has = check_meta_configured(
        &node.metadata,
        &[
            "delivery_dlq_arn",
            "target_dlq_arn",
            "dead_letter_config",
            "delivery_dlq_id",
            "has_delivery_dlq",
            "dlq_arn",
        ],
    ) == Some(true);
    let edge_has = page.topology.edges.iter().any(|e| {
        e.from == node.id
            && e.label
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .contains("dlq")
    });
    meta_has || edge_has
}

fn eventbridge_already_has_retry_policy(node: &Node) -> bool {
    check_meta_configured(&node.metadata, &["retry_policy", "maximum_retry_attempts"])
        .or_else(|| meta_u64(&node.metadata, &["maximum_retry_attempts"]).map(|n| n > 0))
        == Some(true)
}

pub(crate) fn can_fix_eventbridge_delivery(
    doc: &ArchitectureDocument,
    finding: &ArchitectureFinding,
    node: &Node,
    catalog: &CatalogRegistry,
) -> bool {
    if finding.status != FindingStatus::Open {
        return false;
    }
    let Some(page) = doc
        .pages
        .iter()
        .find(|p| p.topology.nodes.iter().any(|n| n.id == node.id))
    else {
        return false;
    };
    let nodes_by_id: BTreeMap<&str, &Node> = page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    if !eventbridge_has_known_target(node, &page.topology.edges, &nodes_by_id, catalog) {
        return false;
    }
    eventbridge_already_has_dlq(page, node) || find_selected_eventbridge_dlq(page, node).is_some()
}

pub(crate) fn fix_eventbridge_delivery_failure(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, node) = ctx.target_node()?;
    let nodes_by_id: BTreeMap<&str, &Node> = page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    if !eventbridge_has_known_target(node, &page.topology.edges, &nodes_by_id, ctx.catalog) {
        return Err(WellArchitectedError::InvalidInput {
            reason: "EventBridge target is unknown; cannot preview target retry/DLQ configuration"
                .to_string(),
        });
    }

    let has_dlq = eventbridge_already_has_dlq(page, node);
    let has_retry = eventbridge_already_has_retry_policy(node);
    let selected_dlq = find_selected_eventbridge_dlq(page, node);
    if !has_dlq && selected_dlq.is_none() {
        return Err(WellArchitectedError::InvalidInput {
            reason: "no existing selected EventBridge delivery DLQ specified; refusing to fabricate SQS queue".to_string(),
        });
    }

    let mut updates: Vec<(&str, Value)> = Vec::new();
    if !has_retry {
        updates.push((
            "retry_policy",
            json!({
                "maximum_retry_attempts": 2,
                "maximum_event_age_in_seconds": 3600
            }),
        ));
    }
    let mut ops = Vec::new();
    let mut summary = format!(
        "Configure EventBridge '{}' delivery retry_policy",
        node.label
    );

    if let Some(target) = selected_dlq {
        if !has_dlq {
            match target {
                SelectedTarget::ExistingNode {
                    node: dlq,
                    field,
                    edge_label,
                } => {
                    let dlq_ref = dlq
                        .aws_ref
                        .as_ref()
                        .and_then(|r| r.arn.as_deref())
                        .or_else(|| meta_str(&dlq.metadata, &["arn", "queue_arn"]))
                        .unwrap_or(dlq.id.as_str());
                    updates.push((field, json!(dlq_ref)));
                    if node.metadata.contains_key("has_delivery_dlq") {
                        updates.push(("has_delivery_dlq", json!(true)));
                    }
                    let already_connected = page
                        .topology
                        .edges
                        .iter()
                        .any(|e| e.from == node.id && e.to == dlq.id);
                    if !already_connected {
                        let mut existing_ids = collect_page_entity_ids(page);
                        let edge_id = next_unique_id("edge_eb_delivery_dlq", &mut existing_ids);
                        ops.push(TopologyOperation::AddEdge {
                            edge: Edge {
                                id: edge_id,
                                from: node.id.clone(),
                                to: dlq.id.clone(),
                                label: Some(edge_label.to_string()),
                                description: Some(format!(
                                    "EventBridge target delivery DLQ for '{}' (distinct from target internal failure handling)",
                                    node.label
                                )),
                                direction: EdgeDirection::OneWay,
                                relation: Some(EdgeRelation::EventTrigger),
                                style: None,
                                iac_dependency: Some(true),
                                simulation_action: None,
                            },
                        });
                    }
                    summary = if !has_retry {
                        format!(
                            "Configure EventBridge '{}' delivery retry_policy and attach existing DLQ '{}'",
                            node.label, dlq.label
                        )
                    } else {
                        format!(
                            "Attach existing EventBridge delivery DLQ '{}' to '{}'",
                            dlq.label, node.label
                        )
                    };
                }
                SelectedTarget::Arn { arn, field } => {
                    updates.push((field, json!(arn)));
                    if node.metadata.contains_key("has_delivery_dlq") {
                        updates.push(("has_delivery_dlq", json!(true)));
                    }
                    summary = if !has_retry {
                        format!(
                            "Configure EventBridge '{}' delivery retry_policy and DLQ '{}'",
                            node.label, arn
                        )
                    } else {
                        format!(
                            "Attach EventBridge delivery DLQ '{}' to '{}'",
                            arn, node.label
                        )
                    };
                }
            }
        }
    }

    if !updates.is_empty() {
        ops.insert(0, merge_node_metadata_op(node, &updates));
    }
    Ok(ctx.build_plan(
        &page.id,
        summary,
        "Configures EventBridge target delivery retry policy and existing delivery DLQ (does not replace Lambda internal failure handling).".to_string(),
        ops,
    ))
}
