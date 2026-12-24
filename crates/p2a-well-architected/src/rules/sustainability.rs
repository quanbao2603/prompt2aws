//! Sustainability pillar rules (`SUS-*`).

use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_compute_caller, is_lambda, is_public_entry, is_rds_or_db, is_s3, meta_bool, meta_str,
    rule_def, FindingDraft, SingleElementFinding,
};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

#[derive(Debug, Default, Clone, Copy)]
pub struct DataTransferEdgeCachingRule;

impl WellArchitectedRule for DataTransferEdgeCachingRule {
    fn id(&self) -> &'static str {
        "SUS-DATA-TRANSFER-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Sustainability
    }

    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Low,
            "Consider edge caching (CloudFront) or serverless scaling to reduce redundant transfer/idle compute",
            "Public web/API entry points serving static or read-heavy traffic benefit from CloudFront edge caching.",
            false,
        )
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        let has_public_entry = ctx
            .all_nodes
            .iter()
            .any(|(_, n)| is_public_entry(n, ctx.catalog));
        let has_cloudfront = ctx
            .all_nodes
            .iter()
            .any(|(_, n)| ctx.catalog.node_has_classification(n, "cloudfront"));
        if has_public_entry && !has_cloudfront {
            let affected: Vec<String> = ctx
                .all_nodes
                .iter()
                .filter(|(_, n)| is_public_entry(n, ctx.catalog))
                .map(|(_, n)| n.id.clone())
                .collect();
            out.push(
                FindingDraft {
                    rule_id: self.id(),
                    pillar: self.pillar(),
                    severity: FindingSeverity::Low,
                    status: FindingStatus::Open,
                    affected_ids: affected,
                    title: "Public entry point lacks edge CDN caching (CloudFront)".to_string(),
                    rationale: "Serving repeat read traffic directly from regional origins increases network transfer energy and egress cost.".to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: ctx.canonical.meta.id.clone(),
                        field: "topology.nodes".to_string(),
                        observed: "public entry without CloudFront CDN".to_string(),
                        expected: "Amazon CloudFront edge caching for cacheable workloads"
                            .to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Evaluate placing Amazon CloudFront in front of public ALB/API Gateway/S3 origins.".to_string(),
                        target_id: None,
                        iac_hint: Some("aws_cloudfront_distribution".to_string()),
                    }],
                    confidence: Confidence::Low,
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct GravitonRightSizingRule;

impl WellArchitectedRule for GravitonRightSizingRule {
    fn id(&self) -> &'static str {
        "SUS-GRAVITON-RIGHTSIZE-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Sustainability
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Low,
            "Prefer AWS Graviton (ARM64) instance families for compute and databases",
            "Migrating x86 compute/RDS/ElastiCache/Lambda workloads to Graviton (t4g/m7g/c7g/r7g/arm64) improves energy efficiency and price-performance.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| {
            is_compute_caller(n, ctx.catalog)
                || is_rds_or_db(n, ctx.catalog)
                || is_lambda(n, ctx.catalog)
        })
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in &ctx.all_nodes {
            if !(is_compute_caller(n, ctx.catalog)
                || is_rds_or_db(n, ctx.catalog)
                || is_lambda(n, ctx.catalog))
            {
                continue;
            }
            let sku = n
                .pricing
                .as_ref()
                .and_then(|p| p.sku.as_deref())
                .or_else(|| {
                    meta_str(
                        &n.metadata,
                        &[
                            "instance_type",
                            "instance_class",
                            "architecture",
                            "runtime_architecture",
                        ],
                    )
                })
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let graviton = meta_bool(&n.metadata, &["graviton", "arm64"]);
            if graviton == Some(true)
                || ["4g", "6g", "7g", "8g", "arm64"]
                    .iter()
                    .any(|g| sku.contains(g))
            {
                continue;
            }
            if graviton == Some(false)
                || [
                    "t3.", "t3a.", "m5.", "m6i.", "c5.", "c6i.", "r5.", "r6i.", "x86_64",
                ]
                .iter()
                .any(|x| sku.contains(x))
            {
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Low,
                        status: FindingStatus::Open,
                        confidence: Confidence::Medium,
                        element_id: &n.id,
                        title: format!("'{}' uses x86 compute instead of Graviton/ARM64", n.label),
                        rationale: "AWS Graviton processors deliver up to 40% better price-performance and lower energy consumption per vCPU.",
                        field: "pricing.sku",
                        observed: if sku.is_empty() {
                            "graviton=false".to_string()
                        } else {
                            sku
                        },
                        expected: "Graviton instance family (t4g/m7g/c7g/r7g/db.t4g/arm64)",
                        remediation_step: "Right-size to Graviton equivalents (e.g. t4g/m7g/c7g or Lambda arm64).",
                        iac_hint: Some("instance_type = \"t4g.medium\" / architectures = [\"arm64\"]"),
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct S3LifecyclePolicyRule;

impl WellArchitectedRule for S3LifecyclePolicyRule {
    fn id(&self) -> &'static str {
        "SUS-S3-LIFECYCLE-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Sustainability
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Low,
            "S3 buckets should configure lifecycle transition or expiration policies",
            "S3 Lifecycle or Intelligent-Tiering rules reduce unnecessary storage footprint and long-term carbon/cost waste.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| is_s3(n, ctx.catalog))
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx.all_nodes.iter().filter(|(_, n)| is_s3(n, ctx.catalog)) {
            let enabled = meta_bool(
                &n.metadata,
                &[
                    "lifecycle_enabled",
                    "lifecycle_policy",
                    "intelligent_tiering",
                ],
            );
            let has_rule = n.metadata.contains_key("lifecycle_rule")
                || n.metadata.contains_key("lifecycle_rules")
                || n.metadata.contains_key("expiration_days");
            if enabled == Some(true) || has_rule {
                continue;
            }
            let (status, severity, conf, obs, suffix) = if enabled == Some(false) {
                (
                    FindingStatus::Open,
                    FindingSeverity::Low,
                    Confidence::High,
                    "lifecycle_enabled=false",
                    "disabled",
                )
            } else {
                (
                    FindingStatus::Unknown,
                    FindingSeverity::Unknown,
                    Confidence::Low,
                    "<missing>",
                    "unspecified",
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
                    title: format!("S3 bucket '{}' lifecycle policy is {suffix}", n.label),
                    rationale: "Without S3 lifecycle transitions or expirations, cold objects and incomplete multipart uploads accumulate indefinitely.",
                    field: "metadata.lifecycle_enabled",
                    observed: obs.to_string(),
                    expected: "lifecycle_enabled=true or lifecycle_rule configured",
                    remediation_step: "Configure aws_s3_bucket_lifecycle_configuration to transition cold objects or expire stale versions.",
                    iac_hint: Some("aws_s3_bucket_lifecycle_configuration"),
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}
