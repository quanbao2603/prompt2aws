//! Default AWS service-slug latency, cold-start, throughput, and queue profiles (`CORE-P2-3`).

use p2a_schema::model::{Node, NodeSimProfile};
use p2a_schema::NodeKind;

/// Returns deterministic baseline simulation defaults for a node based on its AWS catalog slug
/// (falling back to `NodeKind` when `catalog_ref` is absent).
pub(crate) fn default_profile_for_node(node: &Node) -> NodeSimProfile {
    let slug = node
        .catalog_ref
        .as_ref()
        .map(|c| c.slug.as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    let (lat, cold, conc, cache, qmax, rps) = match slug.as_str() {
        "aws-lambda" | "lambda" => (
            Some(35.0),
            Some(true),
            Some(1_000),
            None,
            None,
            Some(1_000.0),
        ),
        "amazon-api-gateway" | "api-gateway" => (
            Some(15.0),
            Some(false),
            Some(10_000),
            None,
            None,
            Some(10_000.0),
        ),
        "elastic-load-balancing" | "alb" | "nlb" => {
            (Some(4.0), Some(false), None, None, None, Some(25_000.0))
        }
        "amazon-cloudfront" | "cloudfront" => (
            Some(8.0),
            Some(false),
            None,
            Some(60.0),
            None,
            Some(50_000.0),
        ),
        "amazon-ec2" | "amazon-elastic-container-service" | "amazon-elastic-kubernetes-service" => {
            (
                Some(25.0),
                Some(false),
                Some(256),
                None,
                Some(128),
                Some(500.0),
            )
        }
        "amazon-rds" | "rds" => (
            Some(18.0),
            Some(false),
            Some(100),
            None,
            Some(64),
            Some(500.0),
        ),
        "amazon-dynamodb" | "dynamodb" => (Some(4.0), Some(false), None, None, None, Some(4_000.0)),
        "amazon-elasticache" | "elasticache" => (
            Some(1.5),
            Some(false),
            None,
            Some(75.0),
            None,
            Some(20_000.0),
        ),
        "amazon-simple-storage-service" | "s3" => {
            (Some(22.0), Some(false), None, None, None, Some(3_500.0))
        }
        "amazon-simple-queue-service"
        | "amazon-simple-notification-service"
        | "amazon-eventbridge" => (
            Some(12.0),
            Some(false),
            None,
            None,
            Some(1_000),
            Some(3_000.0),
        ),
        "amazon-bedrock" | "bedrock" => (
            Some(320.0),
            Some(false),
            Some(50),
            None,
            Some(32),
            Some(50.0),
        ),
        "amazon-cloudwatch"
        | "aws-identity-and-access-management"
        | "aws-waf"
        | "aws-systems-manager" => (Some(6.0), Some(false), None, None, None, None),
        _ => match node.kind {
            NodeKind::Database => (Some(15.0), Some(false), None, None, None, None),
            NodeKind::Queue => (Some(10.0), Some(false), None, None, Some(1_000), None),
            NodeKind::Actor | NodeKind::TrafficSource => {
                (Some(2.0), Some(false), None, None, None, None)
            }
            NodeKind::ExternalSystem => (Some(45.0), Some(false), None, None, None, None),
            _ => (Some(12.0), Some(false), None, None, None, None),
        },
    };

    NodeSimProfile {
        enabled: Some(true),
        latency_ms: lat,
        failure_rate_pct: None,
        concurrency_limit: conc,
        cache_hit_rate_pct: cache,
        queue_max_depth: qmax,
        cold_start_enabled: cold,
        requests_per_second: rps,
        endpoints: Vec::new(),
    }
}

/// Merges service defaults with per-node and document-level simulation overrides.
/// Priority: `doc_override` > `node_explicit` > `default_prof`.
pub(crate) fn merge_node_profile(
    default_prof: NodeSimProfile,
    node_explicit: Option<&NodeSimProfile>,
    doc_override: Option<&NodeSimProfile>,
) -> NodeSimProfile {
    let mut out = default_prof;
    for layer in [node_explicit, doc_override].into_iter().flatten() {
        if layer.enabled.is_some() {
            out.enabled = layer.enabled;
        }
        if layer.latency_ms.is_some() {
            out.latency_ms = layer.latency_ms;
        }
        if layer.failure_rate_pct.is_some() {
            out.failure_rate_pct = layer.failure_rate_pct;
        }
        if layer.concurrency_limit.is_some() {
            out.concurrency_limit = layer.concurrency_limit;
        }
        if layer.cache_hit_rate_pct.is_some() {
            out.cache_hit_rate_pct = layer.cache_hit_rate_pct;
        }
        if layer.queue_max_depth.is_some() {
            out.queue_max_depth = layer.queue_max_depth;
        }
        if layer.cold_start_enabled.is_some() {
            out.cold_start_enabled = layer.cold_start_enabled;
        }
        if layer.requests_per_second.is_some() {
            out.requests_per_second = layer.requests_per_second;
        }
        if !layer.endpoints.is_empty() {
            out.endpoints = layer.endpoints.clone();
        }
    }
    out
}
