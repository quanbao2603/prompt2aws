//! Operational Excellence pillar rules (`OPS-*`).

use std::collections::BTreeMap;

use p2a_schema::{ArchitectureDocument, Edge, EdgeRelation, Node};

use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{
    doc_policy_u64, is_bedrock_node, is_log_group, is_logging_node, is_real_identifier, is_s3,
    is_valid_log_retention_days, meta_bool, meta_str, meta_u64, rule_def, FindingDraft,
    SingleElementFinding, VALID_LOG_RETENTION_DAYS,
};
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
        ctx.all_nodes.iter().any(|(_, n)| is_log_group(n))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx.all_nodes.iter().filter(|(_, n)| is_log_group(n)) {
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

pub(crate) fn is_bedrock_log_edge_target(edge: &Edge, peer: &Node) -> bool {
    if is_log_group(peer) {
        return true;
    }
    if !is_s3(peer) {
        return false;
    }
    let edge_lbl = edge
        .label
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let peer_lbl = format!(
        "{} {} {}",
        peer.id,
        peer.label,
        peer.subtitle.as_deref().unwrap_or_default()
    )
    .to_ascii_lowercase();
    edge.relation == Some(EdgeRelation::Monitoring)
        || edge_lbl.contains("log")
        || edge_lbl.contains("audit")
        || peer_lbl.contains("log")
        || peer_lbl.contains("audit")
}

#[derive(Debug, Default, Clone, Copy)]
pub struct BedrockInvocationLoggingRule;

impl WellArchitectedRule for BedrockInvocationLoggingRule {
    fn id(&self) -> &'static str {
        "OPS-BEDROCK-LOGGING-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::OperationalExcellence
    }

    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Amazon Bedrock workloads should enable model invocation logging to CloudWatch Logs or S3",
            "Requires both invocation logging enablement and a concrete CloudWatch Logs or S3 destination reference; a standalone boolean flag does not pass.",
            false,
        )
    }

    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| is_bedrock_node(n))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            let by_id: BTreeMap<&str, &Node> = page
                .topology
                .nodes
                .iter()
                .map(|n| (n.id.as_str(), n))
                .collect();

            for n in page.topology.nodes.iter().filter(|n| is_bedrock_node(n)) {
                let enabled = meta_bool(
                    &n.metadata,
                    &[
                        "invocation_logging_enabled",
                        "model_invocation_logging_enabled",
                    ],
                );
                let raw_dest = meta_str(
                    &n.metadata,
                    &[
                        "logging_destination",
                        "log_group_name",
                        "log_destination_arn",
                        "s3_bucket",
                        "logging_s3_bucket",
                    ],
                )
                .map(str::trim);
                let valid_dest = raw_dest.filter(|s| is_real_identifier(s));
                let has_edge_dest = page.topology.edges.iter().any(|e| {
                    let peer_id = if e.from == n.id {
                        e.to.as_str()
                    } else if e.to == n.id {
                        e.from.as_str()
                    } else {
                        return false;
                    };
                    by_id
                        .get(peer_id)
                        .copied()
                        .is_some_and(|peer| is_bedrock_log_edge_target(e, peer))
                });

                if enabled == Some(false) {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::Medium,
                            status: FindingStatus::Open,
                            confidence: Confidence::High,
                            element_id: &n.id,
                            title: format!(
                                "Bedrock workload '{}' disables model invocation logging",
                                n.label
                            ),
                            rationale: "Without model invocation logging, GenAI prompt/response troubleshooting and auditability are blind.",
                            field: "metadata.invocation_logging_enabled",
                            observed: "false".to_string(),
                            expected: "invocation_logging_enabled=true with CloudWatch Logs/S3 destination",
                            remediation_step: "Enable invocation logging and connect an existing CloudWatch Log Group or S3 log bucket.",
                            iac_hint: Some("aws_bedrock_model_invocation_logging_configuration"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                    continue;
                }

                if (enabled == Some(true) || valid_dest.is_some())
                    && (valid_dest.is_some() || has_edge_dest)
                {
                    continue;
                }

                if enabled == Some(true) || raw_dest.is_some() || has_edge_dest {
                    let observed = if raw_dest.is_some_and(|s| !is_real_identifier(s)) {
                        raw_dest.unwrap_or_default().to_string()
                    } else if enabled == Some(true) {
                        "invocation_logging_enabled=true without logging_destination".to_string()
                    } else {
                        "log destination connected without invocation_logging_enabled".to_string()
                    };
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::Medium,
                            status: FindingStatus::Open,
                            confidence: Confidence::High,
                            element_id: &n.id,
                            title: format!(
                                "Bedrock workload '{}' lacks complete invocation logging destination",
                                n.label
                            ),
                            rationale: "Boolean invocation_logging_enabled alone does not prove CloudWatch Logs or S3 destination wiring.",
                            field: "metadata.logging_destination",
                            observed,
                            expected: "invocation_logging_enabled=true and CloudWatch Logs/S3 destination",
                            remediation_step: "Attach an existing CloudWatch Log Group or S3 logging destination.",
                            iac_hint: Some("aws_bedrock_model_invocation_logging_configuration"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                    continue;
                }

                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Unknown,
                        status: FindingStatus::Unknown,
                        confidence: Confidence::Low,
                        element_id: &n.id,
                        title: format!(
                            "Bedrock workload '{}' invocation logging posture is unknown",
                            n.label
                        ),
                        rationale: "Missing invocation_logging_enabled and logging_destination metadata is reported as Unknown.",
                        field: "metadata.invocation_logging_enabled",
                        observed: "<missing>".to_string(),
                        expected: "explicit invocation_logging_enabled and logging_destination",
                        remediation_step: "Configure model invocation logging with a CloudWatch Log Group or S3 bucket.",
                        iac_hint: Some("aws_bedrock_model_invocation_logging_configuration"),
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}
