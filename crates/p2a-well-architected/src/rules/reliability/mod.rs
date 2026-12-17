//! Reliability pillar rules (`REL-*`).

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{Edge, Node};
use serde_json::Value;

use crate::rules::helpers::{is_sns, is_sqs, meta_bool};

pub mod compute_db;
pub mod edge_containers;
pub mod eventbridge;
pub mod lambda;

pub use compute_db::{
    DatabaseBackupRetentionRule, MultiAzDatabaseRule, SingleAzNatGatewayRule,
    SingleInstanceComputeRule,
};
pub use edge_containers::{ApiGatewayThrottlingRule, EcsMultiAzRule, EksMultiAzRule};
pub use eventbridge::EventBridgeDeliveryRule;
pub use lambda::LambdaFailureHandlingRule;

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
