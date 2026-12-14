use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Edge, EdgeDirection, Node, NodeKind};
use p2a_schema::{ArchitectureDocument, Severity, ValidationIssue};

use crate::healer::vision_sanity::collect_vision_sanity_issues;

use super::AI_VISION_EDGE_SANITY_CODE;

/// Pure deterministic AWS semantic edge sanity audit helper for Vision reconstructions.
///
/// Checks:
/// 1. Database/table multi-target fan-out (`>= 3` outgoing `OneWay` edges to distinct non-storage targets).
/// 2. Governance/monitoring/billing nodes connected into edge/ingress services or receiving direct
///    edges from an `Actor` (`users`).
pub fn find_suspicious_aws_edge_anomalies(
    doc: &ArchitectureDocument,
    page_id: &str,
) -> Vec<ValidationIssue> {
    let Some(page) = doc.pages.iter().find(|p| p.id == page_id) else {
        return Vec::new();
    };
    let nodes_by_id: BTreeMap<&str, &Node> = page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();

    let mut issues = Vec::new();
    collect_database_fanout_anomalies(
        &page.topology.nodes,
        &page.topology.edges,
        &nodes_by_id,
        &mut issues,
    );
    collect_governance_edge_anomalies(&page.topology.edges, &nodes_by_id, &mut issues);
    collect_vision_sanity_issues(
        &page.topology.nodes,
        &page.topology.edges,
        &nodes_by_id,
        &mut issues,
    );

    issues.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.message.cmp(&b.message)));
    issues
}

fn collect_database_fanout_anomalies(
    nodes: &[Node],
    edges: &[Edge],
    nodes_by_id: &BTreeMap<&str, &Node>,
    issues: &mut Vec<ValidationIssue>,
) {
    for node in nodes {
        if !is_database_node(node) {
            continue;
        }
        let mut fanout_targets: BTreeSet<&str> = BTreeSet::new();
        for edge in edges {
            if edge.from != node.id || edge.direction != EdgeDirection::OneWay || edge.to == node.id
            {
                continue;
            }
            if let Some(target_node) = nodes_by_id.get(edge.to.as_str()) {
                if is_storage_or_backup_node(target_node) {
                    continue;
                }
            }
            fanout_targets.insert(edge.to.as_str());
        }
        if fanout_targets.len() >= 3 {
            let targets_joined: Vec<&str> = fanout_targets.into_iter().collect();
            issues.push(ValidationIssue {
                code: AI_VISION_EDGE_SANITY_CODE.to_string(),
                severity: Severity::Warning,
                path: format!("topology.nodes.{}", node.id),
                message: format!(
                    "database node '{}' (label: '{}') has {} outgoing one_way edges to distinct services [{}]; databases rarely initiate fan-out calls to 3+ services — verify in the attached image whether an adjacent API/orchestrator node (such as AWS AppSync, API Gateway, or AWS Lambda) is the true arrow origin",
                    node.id,
                    node.label,
                    targets_joined.len(),
                    targets_joined.join(", ")
                ),
            });
        }
    }
}

fn collect_governance_edge_anomalies(
    edges: &[Edge],
    nodes_by_id: &BTreeMap<&str, &Node>,
    issues: &mut Vec<ValidationIssue>,
) {
    for edge in edges {
        let Some(from_node) = nodes_by_id.get(edge.from.as_str()).copied() else {
            continue;
        };
        let Some(to_node) = nodes_by_id.get(edge.to.as_str()).copied() else {
            continue;
        };

        if is_governance_monitoring_billing_node(from_node) && is_edge_ingress_node(to_node) {
            issues.push(ValidationIssue {
                code: AI_VISION_EDGE_SANITY_CODE.to_string(),
                severity: Severity::Warning,
                path: format!("topology.edges.{}", edge.id),
                message: format!(
                    "edge '{}' connects governance/monitoring/billing node '{}' ('{}') into edge/ingress service '{}' ('{}'); re-check this arrow's real endpoints in the attached image",
                    edge.id, from_node.id, from_node.label, to_node.id, to_node.label
                ),
            });
        }

        if is_actor_users_node(from_node) && is_governance_monitoring_billing_node(to_node) {
            issues.push(ValidationIssue {
                code: AI_VISION_EDGE_SANITY_CODE.to_string(),
                severity: Severity::Warning,
                path: format!("topology.edges.{}", edge.id),
                message: format!(
                    "edge '{}' connects actor '{}' ('{}') directly to governance/monitoring/billing node '{}' ('{}'); re-check this arrow's real endpoints in the attached image (users typically enter via CloudFront, Route 53, WAF, or API Gateway)",
                    edge.id, from_node.id, from_node.label, to_node.id, to_node.label
                ),
            });
        }
    }
}

pub(crate) fn node_identity_tokens(node: &Node) -> (String, String, String) {
    let entry_id = node
        .catalog_ref
        .as_ref()
        .map(|c| c.entry_id.to_ascii_lowercase())
        .unwrap_or_default();
    let slug = node
        .catalog_ref
        .as_ref()
        .map(|c| c.slug.to_ascii_lowercase())
        .unwrap_or_default();
    let label = node.label.to_ascii_lowercase();
    (entry_id, slug, label)
}

pub(crate) fn is_database_node(node: &Node) -> bool {
    if node.kind == NodeKind::Database {
        return true;
    }
    let (entry_id, slug, label) = node_identity_tokens(node);
    const DB_KEYWORDS: &[&str] = &[
        "dynamodb",
        "rds",
        "aurora",
        "neptune",
        "elasticache",
        "redshift",
    ];
    DB_KEYWORDS
        .iter()
        .any(|kw| entry_id.contains(kw) || slug.contains(kw) || contains_ascii_word(&label, kw))
}

pub(crate) fn is_storage_or_backup_node(node: &Node) -> bool {
    if is_database_node(node) {
        return true;
    }
    let (entry_id, slug, label) = node_identity_tokens(node);
    const STORAGE_KEYWORDS: &[&str] = &[
        "simple-storage-service",
        "glacier",
        "aws-backup",
        "storage-gateway",
        "elastic-file-system",
        "fsx",
    ];
    STORAGE_KEYWORDS
        .iter()
        .any(|kw| entry_id.contains(kw) || slug.contains(kw))
        || contains_ascii_word(&label, "s3")
        || contains_ascii_word(&label, "backup")
        || contains_ascii_word(&label, "glacier")
        || contains_ascii_word(&label, "efs")
        || contains_ascii_word(&label, "fsx")
}

fn is_governance_monitoring_billing_node(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    const GOV_REF_KEYWORDS: &[&str] = &[
        "aws-config",
        "cloudwatch",
        "cloudtrail",
        "cost-and-usage-report",
    ];
    if GOV_REF_KEYWORDS
        .iter()
        .any(|kw| entry_id.contains(kw) || slug.contains(kw))
    {
        return true;
    }
    label.contains("aws config")
        || label.contains("cloudwatch")
        || label.contains("cloudtrail")
        || label.contains("cost and usage report")
        || label.contains("cost & usage report")
}

fn is_edge_ingress_node(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    const INGRESS_REF_KEYWORDS: &[&str] = &["cloudfront", "route-53", "aws-waf", "api-gateway"];
    if INGRESS_REF_KEYWORDS
        .iter()
        .any(|kw| entry_id.contains(kw) || slug.contains(kw))
    {
        return true;
    }
    label.contains("cloudfront")
        || label.contains("route 53")
        || label.contains("route53")
        || contains_ascii_word(&label, "waf")
        || label.contains("api gateway")
}

fn is_actor_users_node(node: &Node) -> bool {
    if node.kind == NodeKind::Actor {
        return true;
    }
    let (entry_id, slug, label) = node_identity_tokens(node);
    entry_id == "resource:general-icons:users"
        || slug == "users"
        || contains_ascii_word(&label, "users")
}

pub(crate) fn contains_ascii_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let right_ok = abs + nlen == bytes.len() || !bytes[abs + nlen].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}
