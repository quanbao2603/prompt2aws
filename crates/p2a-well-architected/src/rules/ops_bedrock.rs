//! Bedrock model invocation logging Operational Excellence rule (`OPS-BEDROCK-LOGGING-001`).

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{Edge, EdgeRelation, Node};

use crate::autofix::{genai_container_fixes, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_bedrock_node, is_log_group, is_real_identifier, is_s3, meta_bool, meta_str, rule_def,
    SingleElementFinding,
};
use crate::rules::{
    AutoFixEligibilityContext, Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule,
};

pub(crate) fn is_bedrock_log_edge_target(
    edge: &Edge,
    peer: &Node,
    catalog: &CatalogRegistry,
) -> bool {
    if is_log_group(peer, catalog) {
        return true;
    }
    if !is_s3(peer, catalog) {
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
        ctx.all_nodes
            .iter()
            .any(|(_, n)| is_bedrock_node(n, ctx.catalog))
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn can_autofix(&self, ctx: &AutoFixEligibilityContext<'_>) -> bool {
        ctx.target_node.is_some_and(|n| {
            genai_container_fixes::can_fix_bedrock_logging(ctx.doc, ctx.finding, n, ctx.catalog)
        })
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(genai_container_fixes::fix_bedrock_logging(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            let by_id: BTreeMap<&str, &Node> = page
                .topology
                .nodes
                .iter()
                .map(|n| (n.id.as_str(), n))
                .collect();

            for n in page
                .topology
                .nodes
                .iter()
                .filter(|n| is_bedrock_node(n, ctx.catalog))
            {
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
                        .is_some_and(|peer| is_bedrock_log_edge_target(e, peer, ctx.catalog))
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
