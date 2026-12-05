//! Shared AWS node classifiers, metadata accessors, and deterministic finding builders.

use std::collections::BTreeMap;

use p2a_schema::{Container, ContainerKind, Node, NodeKind};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::model::{
    ArchitectureFinding, Confidence, FindingEvidence, FindingSeverity, FindingStatus,
    RemediationStep, RuleDefinition, WellArchitectedPillar,
};

pub(crate) fn node_slug(node: &Node) -> String {
    node.catalog_ref
        .as_ref()
        .map(|c| c.slug.to_ascii_lowercase())
        .unwrap_or_else(|| node.label.to_ascii_lowercase())
}

pub(crate) fn is_s3(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("simple-storage-service") || s == "s3" || s.contains("s3-bucket")
}

pub(crate) fn is_iam(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("identity-and-access-management") || s == "iam" || s.contains("iam-role")
}

pub(crate) fn is_rds_or_db(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("rds")
        || s.contains("aurora")
        || s.contains("dynamodb")
        || s.contains("elasticache")
        || s.contains("redshift")
        || matches!(node.kind, NodeKind::Database)
}

pub(crate) fn is_relational_db(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("rds") || s.contains("aurora")
}

pub(crate) fn is_stateful_storage_or_db(node: &Node) -> bool {
    let s = node_slug(node);
    is_rds_or_db(node) || is_s3(node) || s.contains("efs") || s.contains("sqs")
}

pub(crate) fn is_public_entry(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("load-balancing")
        || s.contains("alb")
        || s.contains("api-gateway")
        || s.contains("cloudfront")
}

pub(crate) fn is_nat(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("nat-gateway") || s.contains("nat_gateway")
}

pub(crate) fn is_compute_node(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("ec2") || s.contains("elastic-container-service") || s.contains("ecs")
}

pub(crate) fn is_logging_node(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("cloudwatch") || s.contains("cloudtrail") || s.contains("opensearch")
}

pub(crate) fn is_cache_or_queue(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("elasticache")
        || s.contains("cloudfront")
        || s.contains("sqs")
        || s.contains("eventbridge")
        || s.contains("sns")
}

pub(crate) fn meta_bool(map: &BTreeMap<String, Value>, keys: &[&str]) -> Option<bool> {
    for k in keys {
        if let Some(v) = map.get(*k) {
            if let Some(b) = v.as_bool() {
                return Some(b);
            }
            if let Some(s) = v.as_str() {
                if s.eq_ignore_ascii_case("true") {
                    return Some(true);
                }
                if s.eq_ignore_ascii_case("false") {
                    return Some(false);
                }
            }
        }
    }
    None
}

pub(crate) fn meta_u64(map: &BTreeMap<String, Value>, keys: &[&str]) -> Option<u64> {
    for k in keys {
        if let Some(v) = map.get(*k) {
            if let Some(n) = v.as_u64() {
                return Some(n);
            }
            if let Some(s) = v.as_str() {
                if let Ok(n) = s.parse::<u64>() {
                    return Some(n);
                }
            }
        }
    }
    None
}

pub(crate) fn meta_str<'a>(map: &'a BTreeMap<String, Value>, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(v) = map.get(*k).and_then(Value::as_str) {
            return Some(v);
        }
    }
    None
}

pub(crate) fn container_ancestors_public(
    parent_id: Option<&str>,
    containers: &BTreeMap<&str, &Container>,
) -> bool {
    let mut cur = parent_id;
    let mut depth = 0usize;
    while let Some(pid) = cur {
        if depth > 32 {
            break;
        }
        depth += 1;
        if let Some(c) = containers.get(pid) {
            if matches!(
                c.kind,
                ContainerKind::PublicSubnet | ContainerKind::ExternalZone
            ) {
                return true;
            }
            cur = c.parent.as_deref();
        } else {
            break;
        }
    }
    false
}

/// Computes a deterministic finding ID from `(rule_id, sorted affected_ids)`.
pub fn make_finding_id(rule_id: &str, affected_ids: &[String]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(rule_id.as_bytes());
    hasher.update(b"|");
    let mut sorted = affected_ids.to_vec();
    sorted.sort();
    for id in &sorted {
        hasher.update(id.as_bytes());
        hasher.update(b",");
    }
    let hex_full = hex::encode(hasher.finalize());
    format!(
        "fnd_{}_{}",
        rule_id.to_ascii_lowercase().replace('-', "_"),
        &hex_full[..8]
    )
}

/// Concise builder payload to construct deterministic `ArchitectureFinding` entries.
pub(crate) struct FindingDraft {
    pub(crate) rule_id: &'static str,
    pub(crate) pillar: WellArchitectedPillar,
    pub(crate) severity: FindingSeverity,
    pub(crate) status: FindingStatus,
    pub(crate) affected_ids: Vec<String>,
    pub(crate) title: String,
    pub(crate) rationale: String,
    pub(crate) evidence: Vec<FindingEvidence>,
    pub(crate) remediation: Vec<RemediationStep>,
    pub(crate) confidence: Confidence,
}

impl FindingDraft {
    pub(crate) fn build(self, topo_fp: &str) -> ArchitectureFinding {
        let finding_id = make_finding_id(self.rule_id, &self.affected_ids);
        ArchitectureFinding {
            finding_id,
            rule_id: self.rule_id.to_string(),
            pillar: self.pillar,
            severity: self.severity,
            status: self.status,
            affected_ids: self.affected_ids,
            title: self.title,
            rationale: self.rationale,
            evidence: self.evidence,
            remediation: self.remediation,
            confidence: self.confidence,
            source_fingerprint: topo_fp.to_string(),
            rule_version: "1.0".to_string(),
            active_waiver_id: None,
            waiver_note: None,
            autofix_available: false,
        }
    }
}

pub(crate) fn rule_def(
    rule_id: &str,
    pillar: WellArchitectedPillar,
    default_severity: FindingSeverity,
    title: &str,
    description: &str,
    guardrail: bool,
) -> RuleDefinition {
    RuleDefinition {
        rule_id: rule_id.to_string(),
        version: "1.0".to_string(),
        pillar,
        default_severity,
        title: title.to_string(),
        description: description.to_string(),
        guardrail,
    }
}

/// Concise single-element finding descriptor (open or unknown) to keep rule files terse & readable.
pub(crate) struct SingleElementFinding<'a> {
    pub(crate) rule_id: &'static str,
    pub(crate) pillar: WellArchitectedPillar,
    pub(crate) severity: FindingSeverity,
    pub(crate) status: FindingStatus,
    pub(crate) confidence: Confidence,
    pub(crate) element_id: &'a str,
    pub(crate) title: String,
    pub(crate) rationale: &'a str,
    pub(crate) field: &'a str,
    pub(crate) observed: String,
    pub(crate) expected: &'a str,
    pub(crate) remediation_step: &'a str,
    pub(crate) iac_hint: Option<&'a str>,
}

impl SingleElementFinding<'_> {
    pub(crate) fn build(self, topo_fp: &str) -> ArchitectureFinding {
        FindingDraft {
            rule_id: self.rule_id,
            pillar: self.pillar,
            severity: self.severity,
            status: self.status,
            affected_ids: vec![self.element_id.to_string()],
            title: self.title,
            rationale: self.rationale.to_string(),
            evidence: vec![FindingEvidence {
                element_id: self.element_id.to_string(),
                field: self.field.to_string(),
                observed: self.observed,
                expected: self.expected.to_string(),
            }],
            remediation: vec![RemediationStep {
                step: self.remediation_step.to_string(),
                target_id: Some(self.element_id.to_string()),
                iac_hint: self.iac_hint.map(str::to_string),
            }],
            confidence: self.confidence,
        }
        .build(topo_fp)
    }
}
