//! Pure `CatalogRegistry`-delegated AWS node classifiers (`S3-1`).
//!
//! Zero hardcoded service slug or resource-type match tables — all semantic classification lives in
//! `p2a-catalog::CatalogRegistry` (`AwsServiceDescriptor`).

use p2a_catalog::CatalogRegistry;
use p2a_schema::{ArchitecturePage, EdgeDirection, EdgeRelation, Node};
use std::collections::BTreeMap;

use crate::meta::meta_bool;

pub(crate) const VALID_LOG_RETENTION_DAYS: [u64; 22] = [
    1, 3, 5, 7, 14, 30, 60, 90, 120, 150, 180, 365, 400, 545, 731, 1096, 1827, 2192, 2557, 2922,
    3288, 3653,
];

/// Returns `true` when `days` is one of AWS CloudWatch Logs' documented valid retention values.
pub(crate) fn is_valid_log_retention_days(days: u64) -> bool {
    VALID_LOG_RETENTION_DAYS.contains(&days)
}

pub(crate) fn node_iac_type(node: &Node) -> Option<&str> {
    node.iac
        .as_ref()
        .and_then(|i| i.resource_type.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn is_s3(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "s3")
}

pub(crate) fn is_iam(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.is_iam_node(node)
}

pub(crate) fn is_rds_or_db(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.is_database_node(node)
}

pub(crate) fn is_relational_db(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.is_relational_database_node(node)
}

pub(crate) fn is_stateful_storage_or_db(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.is_stateful_node(node) || catalog.node_has_classification(node, "sqs")
}

pub(crate) fn is_public_entry(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.is_public_entry_node(node)
}

pub(crate) fn is_nat(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "nat")
}

pub(crate) fn is_compute_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "compute_node")
}

pub(crate) fn is_logging_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.is_logging_node(node)
}

pub(crate) fn is_lambda(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "lambda")
}

pub(crate) fn is_eventbridge(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "eventbridge")
}

pub(crate) fn is_eventbridge_bare_bus(
    node: &Node,
    has_outbound_edges: bool,
    catalog: &CatalogRegistry,
) -> bool {
    if !is_eventbridge(node, catalog) {
        return false;
    }
    let has_rule_metadata = node.metadata.contains_key("target_id")
        || node.metadata.contains_key("target_arn")
        || node.metadata.contains_key("targets")
        || node.metadata.contains_key("event_pattern")
        || node.metadata.contains_key("schedule_expression")
        || meta_bool(&node.metadata, &["event_rule", "has_rule"]).unwrap_or(false);
    if has_rule_metadata || has_outbound_edges {
        return false;
    }
    if node.iac.as_ref().is_some_and(|i| {
        i.resource_type
            .as_deref()
            .is_some_and(|rt| rt == "aws_cloudwatch_event_bus" || rt == "AWS::Events::EventBus")
    }) {
        return true;
    }
    let lbl = node.label.to_ascii_lowercase();
    let sub = node
        .subtitle
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let slug = node
        .catalog_ref
        .as_ref()
        .map(|c| c.slug.as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    !lbl.contains("rule")
        && !sub.contains("rule")
        && !lbl.contains("schedule")
        && !sub.contains("schedule")
        && (lbl.contains("bus")
            || sub.contains("bus")
            || slug == "amazon-eventbridge"
            || slug == "eventbridge")
}

pub(crate) fn is_log_group(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "log_group")
}

pub(crate) fn is_ssm_parameter(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "ssm_parameter")
}

pub(crate) fn is_sqs(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "sqs")
}

pub(crate) fn is_sns(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "sns")
}

pub(crate) fn is_sync_caller(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "sync_caller")
}

pub(crate) fn is_async_trigger_source(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "async_trigger")
}

pub(crate) fn is_stream_or_queue_source(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "stream_or_queue")
}

pub(crate) fn is_compute_caller(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "compute_caller")
}

pub(crate) fn is_bedrock_guardrail_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "bedrock_guardrail")
}

pub(crate) fn is_bedrock_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "bedrock") && !is_bedrock_guardrail_node(node, catalog)
}

pub(crate) fn is_apigw_authorizer_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "apigw_authorizer")
}

pub(crate) fn is_apigw_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "apigw") && !is_apigw_authorizer_node(node, catalog)
}

pub(crate) fn is_cloudfront_oac_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "cloudfront_oac")
}

pub(crate) fn is_cloudfront_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "cloudfront") && !is_cloudfront_oac_node(node, catalog)
}

pub(crate) fn is_waf_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "waf")
}

pub(crate) fn is_cognito_or_authorizer_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "cognito_or_authorizer")
}

pub(crate) fn is_ecs_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "ecs") && !catalog.node_has_classification(node, "eks")
}

pub(crate) fn is_eks_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "eks")
}

pub(crate) fn is_log_destination_node(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "log_destination")
}

pub(crate) fn is_cache_or_queue(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "cache_or_queue")
}

pub(crate) fn is_dynamodb(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "dynamodb")
}

pub(crate) fn is_vpc_endpoint(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "vpce")
        || catalog.node_has_classification(node, "privatelink")
}

pub(crate) fn is_alb_or_nlb(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "alb_nlb")
}

pub(crate) fn is_kms_key(node: &Node, catalog: &CatalogRegistry) -> bool {
    catalog.node_has_classification(node, "kms")
}

pub(crate) fn connected_waf_nodes<'a>(
    page: &'a ArchitecturePage,
    cf: &Node,
    by_id: &BTreeMap<&'a str, &'a Node>,
    catalog: &CatalogRegistry,
) -> Vec<&'a Node> {
    page.topology
        .edges
        .iter()
        .filter(|edge| {
            edge.relation == Some(EdgeRelation::Traffic) && (edge.from == cf.id || edge.to == cf.id)
        })
        .filter_map(|edge| {
            let peer_id = if edge.from == cf.id {
                edge.to.as_str()
            } else {
                edge.from.as_str()
            };
            by_id.get(peer_id).copied()
        })
        .filter(|node| is_waf_node(node, catalog))
        .fold(Vec::new(), |mut nodes, node| {
            if !nodes.iter().any(|existing: &&Node| existing.id == node.id) {
                nodes.push(node);
            }
            nodes
        })
}

pub(crate) fn cloudfront_s3_targets<'a>(
    page: &'a ArchitecturePage,
    cf: &Node,
    by_id: &BTreeMap<&'a str, &'a Node>,
    catalog: &CatalogRegistry,
) -> Vec<&'a Node> {
    let mut out = Vec::new();
    for edge in &page.topology.edges {
        let target_id = if edge.from == cf.id {
            edge.to.as_str()
        } else if edge.direction == EdgeDirection::Bidirectional && edge.to == cf.id {
            edge.from.as_str()
        } else {
            continue;
        };
        if let Some(target) = by_id.get(target_id).copied() {
            if is_s3(target, catalog) && !out.iter().any(|n: &&Node| n.id == target.id) {
                out.push(target);
            }
        }
    }
    out
}
