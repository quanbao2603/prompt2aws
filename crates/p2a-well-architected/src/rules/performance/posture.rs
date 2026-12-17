//! Security and Reliability rules added under `CORE-P1-4` (DynamoDB PITR, Edge WAF, KMS rotation).

use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_alb_or_nlb, is_apigw_node, is_cloudfront_node, is_dynamodb, is_kms_key, is_real_identifier,
    meta_bool, meta_str, rule_def, SingleElementFinding,
};
use crate::rules::{
    has_direct_waf_traffic_edge, Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule,
};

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
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_dynamodb(n, ctx.catalog))
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_dynamodb(n, ctx.catalog))
        {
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
        ctx.all_nodes.iter().any(|(_, n)| {
            (is_apigw_node(n, ctx.catalog) || is_alb_or_nlb(n, ctx.catalog))
                && !is_cloudfront_node(n, ctx.catalog)
        })
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            for n in page.topology.nodes.iter().filter(|n| {
                (is_apigw_node(n, ctx.catalog) || is_alb_or_nlb(n, ctx.catalog))
                    && !is_cloudfront_node(n, ctx.catalog)
            }) {
                let waf_enabled = meta_bool(&n.metadata, &["waf_enabled"]);
                let raw_acl = meta_str(&n.metadata, &["waf_web_acl_id", "web_acl_id"]);
                let has_acl = raw_acl.is_some_and(is_real_identifier);
                let has_waf_topo = has_direct_waf_traffic_edge(page, &n.id, ctx.catalog);
                if waf_enabled != Some(false) && (has_acl || has_waf_topo) {
                    continue;
                }
                let (status, severity, conf, obs, suffix) = match (waf_enabled, raw_acl) {
                    (Some(false), _) => (
                        FindingStatus::Open,
                        FindingSeverity::Medium,
                        Confidence::High,
                        "waf_enabled=false".to_string(),
                        "disabled",
                    ),
                    (Some(true), _) => (
                        FindingStatus::Open,
                        FindingSeverity::Medium,
                        Confidence::High,
                        "waf_enabled=true without verified WebACL association".to_string(),
                        "unverified",
                    ),
                    (None, Some(raw)) => (
                        FindingStatus::Open,
                        FindingSeverity::Medium,
                        Confidence::High,
                        format!("invalid or placeholder WebACL id: {raw}"),
                        "misconfigured",
                    ),
                    (None, None) => (
                        FindingStatus::Unknown,
                        FindingSeverity::Unknown,
                        Confidence::Low,
                        "<missing>".to_string(),
                        "unknown",
                    ),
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
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_kms_key(n, ctx.catalog))
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_kms_key(n, ctx.catalog))
        {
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
