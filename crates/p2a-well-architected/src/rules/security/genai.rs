//! GenAI Security rules (`SEC-BEDROCK-GUARDRAILS-001`).

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::Node;

use crate::autofix::{genai_container_fixes, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_bedrock_guardrail_node, is_bedrock_node, is_real_identifier, meta_bool, meta_str, rule_def,
    SingleElementFinding,
};
use crate::rules::{
    AutoFixEligibilityContext, Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule,
};

fn connected_guardrail_has_real_id(
    node: &Node,
    edges: &[p2a_schema::Edge],
    nodes_by_id: &BTreeMap<&str, &Node>,
    catalog: &CatalogRegistry,
) -> bool {
    edges.iter().any(|e| {
        let peer_id = if e.from == node.id {
            e.to.as_str()
        } else if e.to == node.id {
            e.from.as_str()
        } else {
            return false;
        };
        let Some(peer) = nodes_by_id.get(peer_id).copied() else {
            return false;
        };
        if !is_bedrock_guardrail_node(peer, catalog) {
            return false;
        }
        let has_arn = peer
            .aws_ref
            .as_ref()
            .and_then(|r| r.arn.as_deref())
            .is_some_and(is_real_identifier);
        let has_id = meta_str(&peer.metadata, &["guardrail_id", "bedrock_guardrail_id"])
            .is_some_and(is_real_identifier);
        has_arn || has_id
    })
}

fn has_connected_guardrail_node(
    node: &Node,
    edges: &[p2a_schema::Edge],
    nodes_by_id: &BTreeMap<&str, &Node>,
    catalog: &CatalogRegistry,
) -> bool {
    edges.iter().any(|e| {
        let peer_id = if e.from == node.id {
            e.to.as_str()
        } else if e.to == node.id {
            e.from.as_str()
        } else {
            return false;
        };
        nodes_by_id
            .get(peer_id)
            .copied()
            .is_some_and(|peer| is_bedrock_guardrail_node(peer, catalog))
    })
}

#[derive(Debug, Default, Clone, Copy)]
pub struct BedrockGuardrailsRule;

impl WellArchitectedRule for BedrockGuardrailsRule {
    fn id(&self) -> &'static str {
        "SEC-BEDROCK-GUARDRAILS-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Security
    }

    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::High,
            "Amazon Bedrock workloads must attach a configured Bedrock Guardrail",
            "Bedrock inference workloads require an explicit guardrail_id or referenced guardrail resource with a real identifier; boolean guardrails_enabled or placeholders alone never pass.",
            true,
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
            genai_container_fixes::can_fix_bedrock_guardrails(ctx.doc, ctx.finding, n, ctx.catalog)
        })
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(genai_container_fixes::fix_bedrock_guardrails(ctx))
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            let nodes_by_id: BTreeMap<&str, &Node> = page
                .topology
                .nodes
                .iter()
                .map(|n| (n.id.as_str(), n))
                .collect();
            let edges = &page.topology.edges;

            for n in page
                .topology
                .nodes
                .iter()
                .filter(|n| is_bedrock_node(n, ctx.catalog))
            {
                let enabled = meta_bool(&n.metadata, &["guardrails_enabled"]);
                let raw_id =
                    meta_str(&n.metadata, &["guardrail_id", "bedrock_guardrail_id"]).map(str::trim);
                let valid_id = raw_id.filter(|s| is_real_identifier(s));
                let has_placeholder = n.metadata.contains_key("guardrail_placeholder")
                    || raw_id.is_some_and(|s| !is_real_identifier(s));
                let linked_real =
                    connected_guardrail_has_real_id(n, edges, &nodes_by_id, ctx.catalog);
                let linked_any = has_connected_guardrail_node(n, edges, &nodes_by_id, ctx.catalog);

                if enabled == Some(false) {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::High,
                            status: FindingStatus::Open,
                            confidence: Confidence::High,
                            element_id: &n.id,
                            title: format!("Bedrock workload '{}' disables Guardrails", n.label),
                            rationale: "Amazon Bedrock workloads without Guardrails risk prompt injection, PII leakage, and unsafe model outputs.",
                            field: "metadata.guardrails_enabled",
                            observed: "false".to_string(),
                            expected: "non-placeholder guardrail_id with guardrails_enabled != false",
                            remediation_step: "Attach an existing Bedrock Guardrail ID (guardrail_id) and enable guardrails.",
                            iac_hint: Some("aws_bedrock_guardrail + guardrail_identifier"),
                        }
                        .build(ctx.topology_fingerprint),
                    );
                    continue;
                }

                if (valid_id.is_some() || linked_real) && !has_placeholder {
                    continue;
                }

                if enabled == Some(true) || has_placeholder || linked_any {
                    let observed = if has_placeholder {
                        raw_id.unwrap_or("<guardrail_placeholder>").to_string()
                    } else if linked_any {
                        "connected guardrail lacks guardrail_id/ARN".to_string()
                    } else {
                        "guardrails_enabled=true without guardrail_id".to_string()
                    };
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::High,
                            status: FindingStatus::Open,
                            confidence: Confidence::High,
                            element_id: &n.id,
                            title: format!(
                                "Bedrock workload '{}' lacks a concrete guardrail_id reference",
                                n.label
                            ),
                            rationale: "Boolean guardrails_enabled or placeholder values do not prove an active Bedrock Guardrail policy is attached.",
                            field: "metadata.guardrail_id",
                            observed,
                            expected: "concrete non-placeholder guardrail_id",
                            remediation_step: "Reference an existing Bedrock Guardrail resource or guardrail_id.",
                            iac_hint: Some("guardrail_id = aws_bedrock_guardrail.<name>.guardrail_id"),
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
                        title: format!("Bedrock workload '{}' Guardrails posture is unknown", n.label),
                        rationale: "Missing guardrail_id and guardrails_enabled metadata is reported as Unknown rather than passed silently.",
                        field: "metadata.guardrail_id",
                        observed: "<missing>".to_string(),
                        expected: "explicit guardrail_id or guardrails_enabled metadata",
                        remediation_step: "Attach a real Bedrock Guardrail (guardrail_id) or import Bedrock IaC/AWS configuration.",
                        iac_hint: Some("aws_bedrock_guardrail"),
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}
