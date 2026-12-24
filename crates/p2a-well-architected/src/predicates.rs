//! Shared pure topology, retention, throttling, EventBridge, and Bedrock log-target predicates.

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{ArchitectureDocument, Edge, EdgeRelation, Node};
use serde_json::Value;

use crate::classifiers::{
    is_log_group, is_s3, is_sns, is_sqs, is_valid_log_retention_days, VALID_LOG_RETENTION_DAYS,
};
use crate::meta::{doc_policy_f64, doc_policy_u64, meta_bool, meta_f64, meta_u64};
pub(crate) fn policy_log_retention_target(doc: &ArchitectureDocument, node: &Node) -> Option<u64> {
    let raw = meta_u64(
        &node.metadata,
        &[
            "policy_retention_days",
            "required_retention_days",
            "min_retention_days",
        ],
    )
    .or_else(|| {
        doc_policy_u64(
            doc,
            &[
                "log_retention_policy_days",
                "required_log_retention_days",
                "log_retention_days",
            ],
        )
    })?;
    if is_valid_log_retention_days(raw) {
        Some(raw)
    } else {
        VALID_LOG_RETENTION_DAYS.iter().copied().find(|&v| v >= raw)
    }
}

pub(crate) fn current_log_retention_days(node: &Node) -> Option<u64> {
    meta_u64(
        &node.metadata,
        &[
            "retention_in_days",
            "log_retention_days",
            "retention_days",
            "RetentionInDays",
        ],
    )
    .filter(|&d| d > 0)
}

pub(crate) fn is_bedrock_log_edge_target(
    edge: &Edge,
    peer: &Node,
    catalog: &CatalogRegistry,
) -> bool {
    if is_log_group(peer, catalog) {
        return true;
    }
    if !is_s3(peer, catalog) {
        return false;
    }
    let edge_lbl = edge
        .label
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let peer_lbl = format!(
        "{} {} {}",
        peer.id,
        peer.label,
        peer.subtitle.as_deref().unwrap_or_default()
    )
    .to_ascii_lowercase();
    edge.relation == Some(EdgeRelation::Monitoring)
        || edge_lbl.contains("log")
        || edge_lbl.contains("audit")
        || peer_lbl.contains("log")
        || peer_lbl.contains("audit")
}

pub(crate) fn value_is_configured(val: &Value) -> Option<bool> {
    match val {
        Value::Bool(b) => Some(*b),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty()
                || t.eq_ignore_ascii_case("none")
                || t.eq_ignore_ascii_case("false")
                || t.eq_ignore_ascii_case("disabled")
            {
                Some(false)
            } else {
                Some(true)
            }
        }
        Value::Null => Some(false),
        Value::Object(m) => {
            if m.is_empty() {
                Some(false)
            } else if let Some(b) = m.get("enabled").and_then(Value::as_bool) {
                Some(b)
            } else {
                Some(true)
            }
        }
        Value::Array(a) => Some(!a.is_empty()),
        Value::Number(n) => Some(n.as_u64().unwrap_or(0) > 0),
    }
}

pub(crate) fn check_meta_configured(map: &BTreeMap<String, Value>, keys: &[&str]) -> Option<bool> {
    for k in keys {
        if let Some(v) = map.get(*k) {
            if let Some(res) = value_is_configured(v) {
                return Some(res);
            }
        }
    }
    None
}

fn text_indicates_dlq_or_failure(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "dlq",
        "dead letter",
        "dead-letter",
        "dead_letter",
        "on_failure",
        "on-failure",
        "on failure",
        "failure_dest",
        "failure destination",
        "failure-dest",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

pub(crate) fn edge_mentions_dlq(
    edge: &Edge,
    dst: Option<&Node>,
    catalog: &CatalogRegistry,
) -> bool {
    let edge_indicates = text_indicates_dlq_or_failure(&edge.id)
        || edge
            .label
            .as_deref()
            .is_some_and(text_indicates_dlq_or_failure)
        || edge
            .description
            .as_deref()
            .is_some_and(text_indicates_dlq_or_failure);
    let dst_is_queue_or_topic = dst.is_some_and(|n| is_sqs(n, catalog) || is_sns(n, catalog));
    let dst_indicates = dst.is_some_and(|n| {
        meta_bool(&n.metadata, &["is_dlq"]).unwrap_or(false)
            || text_indicates_dlq_or_failure(&n.id)
            || text_indicates_dlq_or_failure(&n.label)
            || n.subtitle
                .as_deref()
                .is_some_and(text_indicates_dlq_or_failure)
    });
    edge_indicates || (dst_is_queue_or_topic && dst_indicates)
}

pub(crate) fn current_apigw_rate_limit(node: &Node) -> Option<f64> {
    meta_f64(&node.metadata, &["throttling_rate_limit", "rate_limit"])
}

pub(crate) fn current_apigw_burst_limit(node: &Node) -> Option<u64> {
    meta_u64(&node.metadata, &["throttling_burst_limit", "burst_limit"])
}

pub(crate) fn policy_apigw_throttling_limits(
    doc: &ArchitectureDocument,
    node: &Node,
) -> Option<(f64, u64)> {
    let rate = meta_f64(
        &node.metadata,
        &[
            "policy_throttling_rate_limit",
            "required_throttling_rate_limit",
            "default_throttling_rate_limit",
        ],
    )
    .or_else(|| {
        doc_policy_f64(
            doc,
            &["apigw_throttling_rate_limit", "throttling_rate_limit"],
        )
    })
    .or_else(|| current_apigw_rate_limit(node).filter(|r| *r > 0.0))?;

    let burst = meta_u64(
        &node.metadata,
        &[
            "policy_throttling_burst_limit",
            "required_throttling_burst_limit",
            "default_throttling_burst_limit",
        ],
    )
    .or_else(|| {
        doc_policy_u64(
            doc,
            &["apigw_throttling_burst_limit", "throttling_burst_limit"],
        )
    })
    .or_else(|| current_apigw_burst_limit(node).filter(|b| *b > 0))?;

    if rate > 0.0 && burst > 0 {
        Some((rate, burst))
    } else {
        None
    }
}

pub(crate) fn eventbridge_has_known_target(
    node: &Node,
    edges: &[Edge],
    nodes_by_id: &BTreeMap<&str, &Node>,
    catalog: &CatalogRegistry,
) -> bool {
    let meta_target =
        check_meta_configured(&node.metadata, &["target_id", "target_arn", "targets"])
            .unwrap_or(false);
    let edge_target = edges.iter().any(|e| {
        e.from == node.id && !edge_mentions_dlq(e, nodes_by_id.get(e.to.as_str()).copied(), catalog)
    });
    meta_target || edge_target
}
