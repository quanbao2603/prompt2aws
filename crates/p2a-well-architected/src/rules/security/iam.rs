//! Evidence-gated IAM least-privilege rule (`SEC-IAM-WILDCARD-001`) respecting AWS action semantics.

use crate::autofix::{iam_ssm_fixes, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{is_iam, rule_def, SingleElementFinding};
use crate::rules::{
    AutoFixEligibilityContext, Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule,
};

pub(crate) use super::iam_policy::{
    collect_statements, evaluate_statement_broadness, extract_iam_narrowing_evidence,
    parse_policy_value, statement_has_broad_principal, IamNarrowingEvidence, StatementAssessment,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct IamWildcardRule;

impl WellArchitectedRule for IamWildcardRule {
    fn id(&self) -> &'static str {
        "SEC-IAM-WILDCARD-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::High,
            "IAM policy must avoid overly broad wildcard actions, resources, or principals",
            "IAM roles and policies should enforce least privilege while respecting AWS non-resource-scoped actions that require Resource '*'.",
            true,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| is_iam(n, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn can_autofix(&self, ctx: &AutoFixEligibilityContext<'_>) -> bool {
        ctx.target_node
            .is_some_and(|n| iam_ssm_fixes::can_fix_iam_wildcard(ctx.finding, n))
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(iam_ssm_fixes::fix_iam_wildcard(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx.all_nodes.iter().filter(|(_, n)| is_iam(n, ctx.catalog)) {
            let Some(policy_val) = parse_policy_value(n) else {
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Unknown,
                        status: FindingStatus::Unknown,
                        confidence: Confidence::Low,
                        element_id: &n.id,
                        title: format!("IAM policy scope for '{}' is unknown", n.label),
                        rationale: "IAM node lacks policy metadata; cannot confirm least privilege.",
                        field: "metadata.policy",
                        observed: "<missing>".to_string(),
                        expected: "explicit policy actions/resources",
                        remediation_step: "Attach least-privilege policy metadata or import IAM policy from Terraform/AWS.",
                        iac_hint: None,
                    }
                    .build(ctx.topology_fingerprint),
                );
                continue;
            };

            let stmts = collect_statements(&policy_val);
            if stmts.is_empty() {
                let raw = policy_val.to_string();
                if raw.contains("\"*\"") || raw.contains(":*") {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::High,
                            status: FindingStatus::Open,
                            confidence: Confidence::Medium,
                            element_id: &n.id,
                            title: format!("IAM entity '{}' contains broad wildcard privileges", n.label),
                            rationale: "Unstructured IAM policy contains wildcard privileges; narrow manually using exact API/resource evidence.",
                            field: "metadata.policy",
                            observed: "unstructured policy contains '*' wildcard".to_string(),
                            expected: "structured statements with scoped actions and ARNs",
                            remediation_step: "Review API usage and manually replace wildcards with explicit actions and resource ARNs.",
                            iac_hint: Some("Use aws_iam_policy_document with scoped actions & resources"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                } else {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::Unknown,
                            status: FindingStatus::Unknown,
                            confidence: Confidence::Low,
                            element_id: &n.id,
                            title: format!("IAM policy structure for '{}' could not be verified", n.label),
                            rationale: "Policy metadata lacks structured Action/Resource statements; cannot verify least privilege.",
                            field: "metadata.policy",
                            observed: "<unstructured>".to_string(),
                            expected: "structured IAM Statement with Action and Resource",
                            remediation_step: "Provide structured IAM statements with explicit Action, Resource, and Effect.",
                            iac_hint: None,
                        }
                        .build(ctx.topology_fingerprint),
                    );
                }
                continue;
            }

            let mut broad_reasons = Vec::new();
            let mut has_unknown = false;
            for stmt in stmts {
                match evaluate_statement_broadness(stmt) {
                    StatementAssessment::Valid => {}
                    StatementAssessment::Broad { reason } => broad_reasons.push(reason),
                    StatementAssessment::Unknown => has_unknown = true,
                }
            }

            if !broad_reasons.is_empty() {
                let has_evidence = extract_iam_narrowing_evidence(n).is_some();
                let step = if has_evidence {
                    "Narrow overly broad statements using verified API/action/resource/principal evidence."
                } else {
                    "Manual review required: collect exact API/action/resource/principal evidence before narrowing wildcards."
                };
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::High,
                        status: FindingStatus::Open,
                        confidence: Confidence::High,
                        element_id: &n.id,
                        title: format!("IAM entity '{}' grants overly broad privileges", n.label),
                        rationale: "Overly broad IAM actions, resource-scoped '*' wildcards, or unrestricted principals violate least privilege.",
                        field: "metadata.policy",
                        observed: broad_reasons.join("; "),
                        expected: "least-privilege actions and scoped resource ARNs (except AWS non-resource-scoped actions)",
                        remediation_step: step,
                        iac_hint: Some("Use aws_iam_policy_document with scoped actions & ARNs"),
                    }
                    .build(ctx.topology_fingerprint),
                );
            } else if has_unknown {
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Unknown,
                        status: FindingStatus::Unknown,
                        confidence: Confidence::Low,
                        element_id: &n.id,
                        title: format!("IAM statement actions for '{}' are incomplete", n.label),
                        rationale: "Statement omits Action list; cannot determine whether Resource scoping is valid.",
                        field: "metadata.policy",
                        observed: "<incomplete statement>".to_string(),
                        expected: "explicit Action and Resource fields",
                        remediation_step: "Specify explicit IAM Action list to verify resource scoping.",
                        iac_hint: None,
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}
