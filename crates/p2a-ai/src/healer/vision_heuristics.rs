//! Pure deterministic Vision connectivity & AWS edge sanity heuristics.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Container, ContainerKind, Edge, EdgeDirection, Node, NodeKind};
use p2a_schema::{ArchitectureDocument, Severity, ValidationIssue};
use serde::{Deserialize, Serialize};

use crate::healer::vision_sanity::{collect_vision_sanity_issues, is_isolated_node_exempt};

/// Diagnostic code emitted when a Vision reconstruction leaves a populated `component_group`
/// completely isolated with zero cross-group edges.
pub const AI_VISION_DISCONNECTED_GROUP_CODE: &str = "AI_VISION_DISCONNECTED_GROUP";

/// Diagnostic code emitted when a Vision reconstruction leaves a node with zero incident edges
/// on a diagram containing 4 or more nodes.
pub const AI_VISION_ISOLATED_NODE_CODE: &str = "AI_VISION_ISOLATED_NODE";

/// Diagnostic code emitted when a Vision reconstruction contains an AWS edge topology anomaly
/// (e.g. database fan-out to 3+ services, or governance/billing service sitting in front of edge ingress).
pub const AI_VISION_EDGE_SANITY_CODE: &str = "AI_VISION_EDGE_SANITY";

/// General Pass-2 prompt code used when auditing complex Vision diagrams (`>= 8` nodes and `>= 6` edges)
/// even when zero heuristic anomalies fired.
pub const AI_VISION_EDGE_AUDIT_CODE: &str = "AI_VISION_EDGE_AUDIT";

/// Summary of an isolated `component_group` detected during Vision connectivity audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisconnectedComponentGroup {
    pub container_id: String,
    pub label: String,
    pub child_node_ids: Vec<String>,
}

/// Pure deterministic Vision connectivity audit helper.
///
/// When a page has `>= 2` containers that hold nodes, returns every `component_group` containing
/// `>= 1` node whose entire subtree (container ID + descendant container IDs + descendant node IDs)
/// has ZERO edges connecting to any node or container outside that subtree.
pub fn find_disconnected_component_groups(
    doc: &ArchitectureDocument,
    page_id: &str,
) -> Vec<DisconnectedComponentGroup> {
    let Some(page) = doc.pages.iter().find(|p| p.id == page_id) else {
        return Vec::new();
    };

    let mut child_containers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut direct_nodes: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for container in &page.topology.containers {
        if let Some(parent_id) = container.parent.as_deref() {
            child_containers
                .entry(parent_id)
                .or_default()
                .push(container.id.as_str());
        }
    }
    for node in &page.topology.nodes {
        if let Some(parent_id) = node.parent.as_deref() {
            direct_nodes
                .entry(parent_id)
                .or_default()
                .push(node.id.as_str());
        }
    }

    let containers_holding_nodes = page
        .topology
        .containers
        .iter()
        .filter(|c| {
            direct_nodes
                .get(c.id.as_str())
                .is_some_and(|nodes| !nodes.is_empty())
        })
        .count();
    if containers_holding_nodes < 2 {
        return Vec::new();
    }

    let mut disconnected = Vec::new();
    for container in &page.topology.containers {
        if container.kind != ContainerKind::ComponentGroup {
            continue;
        }
        let (subtree_ids, mut child_node_ids) =
            collect_container_subtree(container.id.as_str(), &child_containers, &direct_nodes);
        if child_node_ids.is_empty() {
            continue;
        }
        child_node_ids.sort();

        let has_cross_boundary_edge = page.topology.edges.iter().any(|edge| {
            let from_in = subtree_ids.contains(edge.from.as_str());
            let to_in = subtree_ids.contains(edge.to.as_str());
            from_in != to_in
        });
        if !has_cross_boundary_edge {
            disconnected.push(DisconnectedComponentGroup {
                container_id: container.id.clone(),
                label: container.label.clone(),
                child_node_ids,
            });
        }
    }

    disconnected.sort_by(|a, b| a.container_id.cmp(&b.container_id));
    disconnected
}

fn collect_container_subtree<'a>(
    root_id: &'a str,
    child_containers: &BTreeMap<&'a str, Vec<&'a str>>,
    direct_nodes: &BTreeMap<&'a str, Vec<&'a str>>,
) -> (BTreeSet<&'a str>, Vec<String>) {
    let mut subtree_containers: BTreeSet<&'a str> = BTreeSet::new();
    let mut stack: Vec<&'a str> = vec![root_id];
    while let Some(curr) = stack.pop() {
        if subtree_containers.insert(curr) {
            if let Some(children) = child_containers.get(curr) {
                for &child in children {
                    stack.push(child);
                }
            }
        }
    }

    let mut subtree_ids: BTreeSet<&'a str> = subtree_containers.clone();
    let mut child_node_ids = Vec::new();
    for &cid in &subtree_containers {
        if let Some(nodes) = direct_nodes.get(cid) {
            for &nid in nodes {
                subtree_ids.insert(nid);
                child_node_ids.push(nid.to_string());
            }
        }
    }
    (subtree_ids, child_node_ids)
}

/// Pure deterministic Vision audit helper detecting isolated nodes with zero incident edges.
///
/// Returns `(node_id, label, parent_container)` sorted by `node_id` for every node that is not
/// referenced by any edge (`from` or `to`) when `page.topology.nodes.len() >= 4`.
pub fn find_isolated_vision_nodes(
    doc: &ArchitectureDocument,
    page_id: &str,
) -> Vec<(String, String, Option<String>)> {
    let Some(page) = doc.pages.iter().find(|p| p.id == page_id) else {
        return Vec::new();
    };
    if page.topology.nodes.len() < 4 {
        return Vec::new();
    }

    let mut touched_nodes: BTreeSet<&str> = BTreeSet::new();
    for edge in &page.topology.edges {
        touched_nodes.insert(edge.from.as_str());
        touched_nodes.insert(edge.to.as_str());
    }
    let containers_by_id: BTreeMap<&str, &Container> = page
        .topology
        .containers
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();

    let mut isolated: Vec<(String, String, Option<String>)> = page
        .topology
        .nodes
        .iter()
        .filter(|node| {
            !touched_nodes.contains(node.id.as_str())
                && !is_isolated_node_exempt(node, &containers_by_id)
        })
        .map(|node| (node.id.clone(), node.label.clone(), node.parent.clone()))
        .collect();
    isolated.sort_by(|a, b| a.0.cmp(&b.0));
    isolated
}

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

pub(crate) fn collect_vision_audit_issues(
    disconnected: &[DisconnectedComponentGroup],
    isolated: &[(String, String, Option<String>)],
    edge_anomalies: &[ValidationIssue],
    severity: Severity,
) -> Vec<ValidationIssue> {
    let mut out = Vec::with_capacity(disconnected.len() + isolated.len() + edge_anomalies.len());
    out.extend(build_disconnected_group_issues(disconnected, severity));
    out.extend(build_isolated_node_issues(isolated, severity));
    out.extend(edge_anomalies.iter().cloned().map(|mut issue| {
        issue.severity = severity;
        issue
    }));
    out
}

fn build_disconnected_group_issues(
    disconnected: &[DisconnectedComponentGroup],
    severity: Severity,
) -> Vec<ValidationIssue> {
    disconnected
        .iter()
        .map(|g| ValidationIssue {
            code: AI_VISION_DISCONNECTED_GROUP_CODE.to_string(),
            severity,
            path: format!("topology.containers.{}", g.container_id),
            message: format!(
                "component_group '{}' (label: '{}', child nodes: [{}]) has zero edges connecting to any node or container outside this group; re-check the attached image for missed cross-group arrows, branched T-junctions, or container-border connectors",
                g.container_id,
                g.label,
                g.child_node_ids.join(", ")
            ),
        })
        .collect()
}

fn build_isolated_node_issues(
    isolated: &[(String, String, Option<String>)],
    severity: Severity,
) -> Vec<ValidationIssue> {
    isolated
        .iter()
        .map(|(node_id, label, parent)| {
            let parent_desc = parent
                .as_deref()
                .map(|p| format!(", parent: '{p}'"))
                .unwrap_or_default();
            ValidationIssue {
                code: AI_VISION_ISOLATED_NODE_CODE.to_string(),
                severity,
                path: format!("topology.nodes.{node_id}"),
                message: format!(
                    "node '{node_id}' (label: '{label}'{parent_desc}) has zero incident edges; re-check the attached diagram image for missed incoming or outgoing arrows connected to this node"
                ),
            }
        })
        .collect()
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
