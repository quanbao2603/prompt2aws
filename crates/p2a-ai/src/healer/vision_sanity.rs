//! Pure deterministic sanity checks for Vision-reconstructed callout/legend fake nodes
//! and passive-service reversed `OneWay` arrows (`DynamoDB -> Lambda`, `Cognito -> API Gateway`,
//! `KMS -> S3/RDS`, `Backup -> DB/S3`).

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Container, ContainerKind, Edge, EdgeDirection, Node};
use p2a_schema::{Severity, ValidationIssue};

use crate::healer::vision_heuristics::{
    contains_ascii_word, is_database_node, is_storage_or_backup_node, node_identity_tokens,
    AI_VISION_EDGE_SANITY_CODE,
};

pub(crate) fn is_isolated_node_exempt(
    node: &Node,
    containers_by_id: &BTreeMap<&str, &Container>,
) -> bool {
    let mut has_legend_ancestor = false;
    let mut has_cross_cutting_label_ancestor = false;
    let mut has_vpc_ancestor = false;

    let mut visited: BTreeSet<&str> = BTreeSet::new();
    let mut cursor = node.parent.as_deref();
    while let Some(cid) = cursor {
        if !visited.insert(cid) {
            break;
        }
        let Some(container) = containers_by_id.get(cid).copied() else {
            break;
        };
        let label_lower = container.label.to_ascii_lowercase();
        if label_lower.contains("legend") {
            has_legend_ancestor = true;
        }
        if is_cross_cutting_container_label(&label_lower) {
            has_cross_cutting_label_ancestor = true;
        }
        if container.kind == ContainerKind::Vpc {
            has_vpc_ancestor = true;
        }
        cursor = container.parent.as_deref();
    }

    if is_strict_workload_node(node) {
        return has_legend_ancestor;
    }

    if has_cross_cutting_label_ancestor {
        return true;
    }
    if is_decorative_vpc_node(node) && has_vpc_ancestor {
        return true;
    }
    if is_governance_security_monitoring_icon(node) && has_cross_cutting_label_ancestor {
        return true;
    }
    false
}

fn is_cross_cutting_container_label(label_lower: &str) -> bool {
    const CROSS_CUTTING_LABELS: &[&str] = &[
        "security",
        "monitoring",
        "governance",
        "baseline",
        "legend",
        "observability",
        "compliance",
        "audit",
        "cross-cutting",
        "cross cutting",
    ];
    CROSS_CUTTING_LABELS
        .iter()
        .any(|kw| label_lower.contains(kw))
}

fn is_strict_workload_node(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    let tail = entry_id.rsplit(':').next().unwrap_or(entry_id.as_str());
    const STRICT_SLUGS: &[&str] = &[
        "amazon-elastic-container-registry",
        "amazon-elastic-container-registry-image",
        "aws-lambda",
        "amazon-elastic-container-service",
        "amazon-elastic-kubernetes-service",
        "aws-fargate",
        "amazon-ec2",
        "amazon-simple-storage-service",
        "amazon-rds",
        "amazon-dynamodb",
        "amazon-aurora",
        "amazon-neptune",
        "amazon-athena",
        "amazon-redshift",
        "aws-glue",
        "amazon-simple-queue-service",
        "amazon-simple-notification-service",
        "amazon-eventbridge",
        "aws-step-functions",
        "amazon-api-gateway",
        "aws-appsync",
        "ecr",
        "lambda",
        "ecs",
        "eks",
        "fargate",
        "ec2",
        "s3",
        "rds",
        "dynamodb",
        "aurora",
        "neptune",
        "athena",
        "redshift",
        "glue",
        "sqs",
        "sns",
        "eventbridge",
        "step-functions",
        "api-gateway",
        "appsync",
    ];
    if STRICT_SLUGS.iter().any(|s| slug == *s || tail == *s) {
        return true;
    }
    const STRICT_WORDS: &[&str] = &[
        "ecr",
        "lambda",
        "ecs",
        "eks",
        "fargate",
        "ec2",
        "s3",
        "rds",
        "dynamodb",
        "aurora",
        "neptune",
        "athena",
        "redshift",
        "glue",
        "sqs",
        "sns",
        "eventbridge",
        "appsync",
    ];
    STRICT_WORDS.iter().any(|w| contains_ascii_word(&label, w))
        || label.contains("step functions")
        || label.contains("api gateway")
        || label.contains("elastic container registry")
        || label.contains("simple storage service")
}

fn is_decorative_vpc_node(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    let tail = entry_id.rsplit(':').next().unwrap_or(entry_id.as_str());
    tail == "amazon-virtual-private-cloud"
        || slug == "amazon-virtual-private-cloud"
        || slug == "vpc"
        || label == "amazon vpc"
        || label == "amazon virtual private cloud"
        || label == "vpc"
}

fn is_governance_security_monitoring_icon(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    const GOV_SLUGS: &[&str] = &[
        "aws-identity-and-access-management",
        "aws-key-management-service",
        "aws-cloudtrail",
        "amazon-cloudwatch",
        "aws-systems-manager",
        "aws-config",
        "amazon-guardduty",
        "aws-certificate-manager",
    ];
    if GOV_SLUGS
        .iter()
        .any(|s| entry_id.contains(s) || slug.contains(s))
    {
        return true;
    }
    const GOV_WORDS: &[&str] = &["iam", "kms", "cloudtrail", "cloudwatch", "guardduty", "acm"];
    GOV_WORDS.iter().any(|w| contains_ascii_word(&label, w))
        || label.contains("systems manager")
        || label.contains("aws config")
        || label.contains("certificate manager")
}

pub(crate) fn collect_vision_sanity_issues(
    nodes: &[Node],
    edges: &[Edge],
    nodes_by_id: &BTreeMap<&str, &Node>,
    issues: &mut Vec<ValidationIssue>,
) {
    collect_callout_and_legend_node_anomalies(nodes, issues);
    collect_passive_reversed_arrow_anomalies(edges, nodes_by_id, issues);
}

fn collect_callout_and_legend_node_anomalies(nodes: &[Node], issues: &mut Vec<ValidationIssue>) {
    for node in nodes {
        if is_callout_or_legend_fake_node(&node.label) {
            issues.push(ValidationIssue {
                code: AI_VISION_EDGE_SANITY_CODE.to_string(),
                severity: Severity::Warning,
                path: format!("topology.nodes.{}", node.id),
                message: format!(
                    "node '{}' (label: '{}') appears to be a diagram callout badge, error-loop marker, or legend artifact rather than an architecture component; move step numbers or 'Er' labels onto edge.label and omit legend boxes",
                    node.id, node.label
                ),
            });
        }
    }
}

fn collect_passive_reversed_arrow_anomalies(
    edges: &[Edge],
    nodes_by_id: &BTreeMap<&str, &Node>,
    issues: &mut Vec<ValidationIssue>,
) {
    for edge in edges {
        if edge.direction != EdgeDirection::OneWay {
            continue;
        }
        let Some(from_node) = nodes_by_id.get(edge.from.as_str()).copied() else {
            continue;
        };
        let Some(to_node) = nodes_by_id.get(edge.to.as_str()).copied() else {
            continue;
        };

        let reason = if is_database_node(from_node) && is_compute_or_api_node(to_node) {
            Some("passive database node originates a one_way arrow toward compute/API service")
        } else if is_cognito_node(from_node) && is_api_gateway_or_appsync_node(to_node) {
            Some("Cognito identity pool/authorizer originates a one_way arrow toward API Gateway/AppSync")
        } else if is_kms_node(from_node)
            && (is_database_node(to_node) || is_storage_or_backup_node(to_node))
        {
            Some("KMS key originates a one_way arrow toward storage/database/backup resource")
        } else if is_backup_node(from_node)
            && (is_database_node(to_node)
                || is_compute_or_api_node(to_node)
                || is_primary_storage_node(to_node))
        {
            Some("AWS Backup originates a one_way arrow toward source database/storage/compute")
        } else {
            None
        };

        if let Some(reason_desc) = reason {
            issues.push(ValidationIssue {
                code: AI_VISION_EDGE_SANITY_CODE.to_string(),
                severity: Severity::Warning,
                path: format!("topology.edges.{}", edge.id),
                message: format!(
                    "suspicious reversed one_way edge '{}': {} ('{}' [{}] -> '{}' [{}]); verify arrowhead direction in the attached diagram image",
                    edge.id,
                    reason_desc,
                    from_node.id,
                    from_node.label,
                    to_node.id,
                    to_node.label
                ),
            });
        }
    }
}

pub(crate) fn is_callout_or_legend_fake_node(label: &str) -> bool {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.len() <= 2
        && trimmed.bytes().all(|b| b.is_ascii_digit())
        && trimmed.parse::<u8>().is_ok_and(|n| (1..=99).contains(&n))
    {
        return true;
    }

    let norm = normalize_ascii_words(trimmed);
    if norm == "er"
        || norm == "error path"
        || norm == "error path er"
        || norm == "asynchronous trigger"
        || norm == "legend"
        || norm == "a typical block"
        || norm.starts_with("legend ")
        || norm.ends_with(" legend")
    {
        return true;
    }
    contains_ascii_word(&norm, "error path")
        || contains_ascii_word(&norm, "asynchronous trigger")
        || contains_ascii_word(&norm, "a typical block")
}

fn normalize_ascii_words(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn is_compute_or_api_node(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    const KEYWORDS: &[&str] = &[
        "aws-lambda",
        "aws-fargate",
        "amazon-elastic-container-service",
        "amazon-elastic-kubernetes-service",
        "amazon-ec2",
        "amazon-api-gateway",
        "aws-appsync",
        "aws-step-functions",
    ];
    KEYWORDS
        .iter()
        .any(|kw| entry_id.contains(kw) || slug.contains(kw))
        || contains_ascii_word(&label, "lambda")
        || contains_ascii_word(&label, "fargate")
        || contains_ascii_word(&label, "ecs")
        || contains_ascii_word(&label, "eks")
        || contains_ascii_word(&label, "ec2")
        || label.contains("api gateway")
        || contains_ascii_word(&label, "appsync")
        || label.contains("step functions")
}

fn is_cognito_node(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    entry_id.contains("amazon-cognito")
        || slug.contains("cognito")
        || contains_ascii_word(&label, "cognito")
}

fn is_api_gateway_or_appsync_node(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    entry_id.contains("amazon-api-gateway")
        || entry_id.contains("aws-appsync")
        || slug.contains("api-gateway")
        || slug.contains("appsync")
        || label.contains("api gateway")
        || contains_ascii_word(&label, "appsync")
}

fn is_kms_node(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    entry_id.contains("aws-key-management-service")
        || slug == "kms"
        || slug.contains("key-management-service")
        || contains_ascii_word(&label, "kms")
        || label.contains("key management service")
}

fn is_backup_node(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    entry_id.contains("aws-backup")
        || slug.contains("aws-backup")
        || slug.contains("backup-vault")
        || contains_ascii_word(&label, "backup")
}

fn is_primary_storage_node(node: &Node) -> bool {
    let (entry_id, slug, label) = node_identity_tokens(node);
    entry_id.contains("amazon-simple-storage-service")
        || entry_id.contains("amazon-efs")
        || slug.contains("simple-storage-service")
        || slug.contains("amazon-efs")
        || contains_ascii_word(&label, "s3")
        || contains_ascii_word(&label, "efs")
}
