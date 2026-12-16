//! Operational Excellence pillar rules (`OPS-*`).

use p2a_schema::{ArchitectureDocument, Node};

use crate::autofix::{ops_fixes, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{
    doc_policy_u64, is_log_group, is_logging_node, is_valid_log_retention_days, meta_u64, rule_def,
    FindingDraft, SingleElementFinding, VALID_LOG_RETENTION_DAYS,
};
use crate::rules::{
    AutoFixEligibilityContext, Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule,
};

pub(crate) use super::ops_bedrock::is_bedrock_log_edge_target;
pub use super::ops_bedrock::BedrockInvocationLoggingRule;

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

    fn supports_autofix(&self) -> bool {
        true
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(ops_fixes::fix_audit_logging_missing(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        if !ctx.all_nodes.is_empty()
            && !ctx
                .all_nodes
                .iter()
                .any(|(_, n)| is_logging_node(n, ctx.catalog))
        {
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

pub(crate) fn policy_log_retention_target(doc: &ArchitectureDocument, node: &Node) -> Option<u64> {
    let raw = meta_u64(
        &node.metadata,
        &[
            "policy_retention_days",
            "required_retention_days",
            "min_retention_days",
        ],
    )
    .or_else(|| {
        doc_policy_u64(
            doc,
            &[
                "log_retention_policy_days",
                "required_log_retention_days",
                "log_retention_days",
            ],
        )
    })?;
    if is_valid_log_retention_days(raw) {
        Some(raw)
    } else {
        VALID_LOG_RETENTION_DAYS.iter().copied().find(|&v| v >= raw)
    }
}

pub(crate) fn current_log_retention_days(node: &Node) -> Option<u64> {
    meta_u64(
        &node.metadata,
        &["retention_in_days", "retention_days", "RetentionInDays"],
    )
    .filter(|&d| d > 0)
}

#[derive(Debug, Default, Clone, Copy)]
pub struct LogRetentionPolicyRule;

impl WellArchitectedRule for LogRetentionPolicyRule {
    fn id(&self) -> &'static str {
        "OPS-LOG-RETENTION-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::OperationalExcellence
    }

    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Explicit CloudWatch Log Groups should enforce valid policy retention",
            "Checks explicit CloudWatch Log Groups against user/policy retention requirements using valid AWS retention values without shortening existing retention.",
            false,
        )
    }

    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_log_group(n, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn can_autofix(&self, ctx: &AutoFixEligibilityContext<'_>) -> bool {
        ctx.target_node
            .is_some_and(|n| ops_fixes::can_fix_log_retention(ctx.doc, ctx.finding, n))
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(ops_fixes::fix_log_retention(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_log_group(n, ctx.catalog))
        {
            let current = current_log_retention_days(n);
            let policy_target = policy_log_retention_target(ctx.canonical, n);

            match (current, policy_target) {
                (Some(days), _) if !is_valid_log_retention_days(days) => out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Medium,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!(
                            "Log group '{}' retention ({days}d) is not a valid AWS CloudWatch value",
                            n.label
                        ),
                        rationale: "CloudWatch Logs PutRetentionPolicy accepts only AWS-defined retention day values (1..=3653).",
                        field: "metadata.retention_in_days",
                        observed: format!("{days} days (invalid AWS value)"),
                        expected: "valid AWS CloudWatch retention_in_days",
                        remediation_step: "Set a valid AWS CloudWatch retention value meeting policy (>= current retention).",
                        iac_hint: Some("retention_in_days = 30"),
                    }
                    .build(ctx.topology_fingerprint),
                ),
                (Some(days), Some(req)) if days < req => out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Medium,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!(
                            "Log group '{}' retention ({days}d) is below policy minimum ({req}d)",
                            n.label
                        ),
                        rationale: "Log retention below compliance/audit policy risks losing incident investigation evidence.",
                        field: "metadata.retention_in_days",
                        observed: format!("{days} days"),
                        expected: ">= policy retention",
                        remediation_step: "Increase retention_in_days to the policy-specified valid AWS value (never shorten).",
                        iac_hint: Some("retention_in_days on aws_cloudwatch_log_group"),
                    }
                    .build(ctx.topology_fingerprint),
                ),
                (Some(_), _) => {}
                (None, Some(req)) => out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Medium,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!(
                            "Log group '{}' lacks explicit retention_in_days (policy requires {req}d)",
                            n.label
                        ),
                        rationale: "CloudWatch Log Groups without retention_in_days retain logs indefinitely or drift from audit policy.",
                        field: "metadata.retention_in_days",
                        observed: "<missing>".to_string(),
                        expected: "policy-specified valid AWS retention_in_days",
                        remediation_step: "Set retention_in_days to the policy-specified valid AWS retention value while preserving log group identity.",
                        iac_hint: Some("retention_in_days on aws_cloudwatch_log_group"),
                    }
                    .build(ctx.topology_fingerprint),
                ),
                (None, None) => out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Unknown,
                        status: FindingStatus::Unknown,
                        confidence: Confidence::Low,
                        element_id: &n.id,
                        title: format!("Log group '{}' retention policy is unspecified", n.label),
                        rationale: "Log group omits retention_in_days and no policy retention target is set; cannot fabricate retention without risking evidence loss.",
                        field: "metadata.retention_in_days",
                        observed: "<missing>".to_string(),
                        expected: "explicit valid AWS retention_in_days",
                        remediation_step: "Specify retention_in_days or policy_retention_days in metadata/policy.",
                        iac_hint: None,
                    }
                    .build(ctx.topology_fingerprint),
                ),
            }
        }
    }
}
