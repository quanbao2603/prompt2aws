//! Security and Reliability rules added under `CORE-P1-4` (DynamoDB PITR, Edge WAF, KMS rotation).

use std::collections::BTreeSet;

use p2a_schema::Node;

use super::is_dynamodb;
use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_apigw_node, is_waf_node, meta_bool, meta_str, node_iac_type, node_slug, rule_def,
    SingleElementFinding,
};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

fn is_alb_or_nlb(n: &Node) -> bool {
    let s = node_slug(n);
    s.contains("load-balancing") || s.contains("alb") || s == "elb"
}

fn is_kms_key(n: &Node) -> bool {
    if matches!(node_iac_type(n), Some("aws_kms_key" | "AWS::KMS::Key")) {
        return true;
    }
    let s = node_slug(n);
    s == "kms" || s == "aws-kms" || s.contains("key-management-service")
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DynamoDbPitrRule;

impl WellArchitectedRule for DynamoDbPitrRule {
    fn id(&self) -> &'static str {
        "REL-DYNAMODB-PITR-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Reliability
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "DynamoDB tables should enable Point-in-Time Recovery (PITR)",
            "Enabling DynamoDB PITR provides continuous per-second backups to protect against accidental writes or deletes.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| is_dynamodb(n))
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx.all_nodes.iter().filter(|(_, n)| is_dynamodb(n)) {
            let pitr = meta_bool(
                &n.metadata,
                &["pitr_enabled", "point_in_time_recovery", "backup_enabled"],
            );
            if pitr == Some(true) {
                continue;
            }
            let (status, severity, conf, obs, msg) = if pitr == Some(false) {
                (
                    FindingStatus::Open,
                    FindingSeverity::Medium,
                    Confidence::High,
                    "false",
                    "disables Point-in-Time Recovery (PITR)",
                )
            } else {
                (
                    FindingStatus::Unknown,
                    FindingSeverity::Unknown,
                    Confidence::Low,
                    "<missing>",
                    "PITR status is unknown",
                )
            };
            out.push(
                SingleElementFinding {
                    rule_id: self.id(),
                    pillar: self.pillar(),
                    severity,
                    status,
                    confidence: conf,
                    element_id: &n.id,
                    title: format!("DynamoDB table '{}' {msg}", n.label),
                    rationale: "Without PITR, accidental item overwrites or table corruptions cannot be restored to a prior second.",
                    field: "metadata.pitr_enabled",
                    observed: obs.to_string(),
                    expected: "pitr_enabled=true",
                    remediation_step: "Enable point_in_time_recovery { enabled = true } on the DynamoDB table.",
                    iac_hint: Some("point_in_time_recovery { enabled = true }"),
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct EdgeWafAttachmentRule;

impl WellArchitectedRule for EdgeWafAttachmentRule {
    fn id(&self) -> &'static str {
        "SEC-EDGE-WAF-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Public ALB and API Gateway endpoints should attach AWS WAFv2",
            "Regional Application Load Balancers and API Gateways should associate an AWS WAFv2 WebACL for L7 protection.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_apigw_node(n) || is_alb_or_nlb(n))
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            let waf_ids: BTreeSet<&str> = page
                .topology
                .nodes
                .iter()
                .filter(|n| is_waf_node(n))
                .map(|n| n.id.as_str())
                .collect();
            for n in page
                .topology
                .nodes
                .iter()
                .filter(|n| is_apigw_node(n) || is_alb_or_nlb(n))
            {
                let waf_enabled = meta_bool(&n.metadata, &["waf_enabled"]);
                let has_acl = meta_str(&n.metadata, &["waf_web_acl_id", "web_acl_id"])
                    .is_some_and(|s| !s.trim().is_empty());
                let has_edge = page.topology.edges.iter().any(|e| {
                    (e.from == n.id && waf_ids.contains(e.to.as_str()))
                        || (e.to == n.id && waf_ids.contains(e.from.as_str()))
                });
                if waf_enabled == Some(true) || has_acl || has_edge {
                    continue;
                }
                let (status, severity, conf, obs, suffix) = if waf_enabled == Some(false) {
                    (
                        FindingStatus::Open,
                        FindingSeverity::Medium,
                        Confidence::High,
                        "waf_enabled=false",
                        "disabled",
                    )
                } else {
                    (
                        FindingStatus::Unknown,
                        FindingSeverity::Unknown,
                        Confidence::Low,
                        "<missing>",
                        "unknown",
                    )
                };
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity,
                        status,
                        confidence: conf,
                        element_id: &n.id,
                        title: format!("Edge endpoint '{}' AWS WAF attachment is {suffix}", n.label),
                        rationale: "Public ALB and API Gateway stages without AWS WAFv2 lack OWASP/rate-limiting protection.",
                        field: "metadata.waf_web_acl_id",
                        observed: obs.to_string(),
                        expected: "waf_web_acl_id or connected AWS WAFv2 node",
                        remediation_step: "Associate an aws_wafv2_web_acl with the ALB or API Gateway stage.",
                        iac_hint: Some("aws_wafv2_web_acl_association"),
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct KmsKeyRotationRule;

impl WellArchitectedRule for KmsKeyRotationRule {
    fn id(&self) -> &'static str {
        "SEC-KMS-ROTATION-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Customer-managed KMS keys must enable automatic key rotation",
            "AWS KMS CMKs should set enable_key_rotation = true to rotate cryptographic backing keys annually.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| is_kms_key(n))
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx.all_nodes.iter().filter(|(_, n)| is_kms_key(n)) {
            let rot = meta_bool(
                &n.metadata,
                &[
                    "enable_key_rotation",
                    "key_rotation_enabled",
                    "rotation_enabled",
                ],
            );
            if rot == Some(true) {
                continue;
            }
            let (status, severity, conf, obs, msg) = if rot == Some(false) {
                (
                    FindingStatus::Open,
                    FindingSeverity::Medium,
                    Confidence::High,
                    "false",
                    "disables automatic key rotation",
                )
            } else {
                (
                    FindingStatus::Unknown,
                    FindingSeverity::Unknown,
                    Confidence::Low,
                    "<missing>",
                    "rotation posture is unknown",
                )
            };
            out.push(
                SingleElementFinding {
                    rule_id: self.id(),
                    pillar: self.pillar(),
                    severity,
                    status,
                    confidence: conf,
                    element_id: &n.id,
                    title: format!("KMS key '{}' {msg}", n.label),
                    rationale: "Disabling annual KMS key rotation increases blast radius if backing key material is exposed.",
                    field: "metadata.enable_key_rotation",
                    observed: obs.to_string(),
                    expected: "enable_key_rotation=true",
                    remediation_step: "Set enable_key_rotation = true on the customer-managed KMS key.",
                    iac_hint: Some("enable_key_rotation = true"),
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}
