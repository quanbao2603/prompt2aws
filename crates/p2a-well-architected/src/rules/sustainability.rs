//! Sustainability pillar rules (`SUS-*`).

use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{is_public_entry, FindingDraft};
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
        RuleDefinition {
            rule_id: self.id().to_string(),
            version: "1.0".to_string(),
            pillar: self.pillar(),
            default_severity: FindingSeverity::Low,
            title: "Consider edge caching (CloudFront) or serverless scaling to reduce redundant transfer/idle compute".to_string(),
            description: "Public web/API entry points serving static or read-heavy traffic benefit from CloudFront edge caching.".to_string(),
            guardrail: false,
        }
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
