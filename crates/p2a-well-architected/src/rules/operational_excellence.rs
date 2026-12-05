//! Operational Excellence pillar rules (`OPS-*`).

use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{is_logging_node, FindingDraft};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

#[derive(Debug, Default, Clone, Copy)]
pub struct AuditLoggingMissingRule;

impl WellArchitectedRule for AuditLoggingMissingRule {
    fn id(&self) -> &'static str {
        "OPS-AUDIT-LOGGING-MISSING-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::OperationalExcellence
    }

    fn definition(&self) -> RuleDefinition {
        RuleDefinition {
            rule_id: self.id().to_string(),
            version: "1.0".to_string(),
            pillar: self.pillar(),
            default_severity: FindingSeverity::Medium,
            title: "Workload should include centralized CloudWatch/CloudTrail audit logging"
                .to_string(),
            description: "Include CloudWatch Logs or CloudTrail observability for operational troubleshooting and audit trails.".to_string(),
            guardrail: false,
        }
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        if !ctx.all_nodes.is_empty() && !ctx.all_nodes.iter().any(|(_, n)| is_logging_node(n)) {
            let affected = vec![ctx.canonical.meta.id.clone()];
            out.push(
                FindingDraft {
                    rule_id: self.id(),
                    pillar: self.pillar(),
                    severity: FindingSeverity::Medium,
                    status: FindingStatus::Open,
                    affected_ids: affected,
                    title: "No centralized CloudWatch or CloudTrail audit logging node found"
                        .to_string(),
                    rationale: "Centralized observability and API audit logging are core Operational Excellence controls.".to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: ctx.canonical.meta.id.clone(),
                        field: "topology.nodes".to_string(),
                        observed: "0 CloudWatch/CloudTrail nodes".to_string(),
                        expected: ">= 1 centralized observability/audit service".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Add Amazon CloudWatch Logs and AWS CloudTrail for operational metrics and security audits.".to_string(),
                        target_id: None,
                        iac_hint: Some("aws_cloudwatch_log_group + aws_cloudtrail".to_string()),
                    }],
                    confidence: Confidence::Medium,
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}
