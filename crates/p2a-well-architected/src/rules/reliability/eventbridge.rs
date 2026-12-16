//! EventBridge delivery-failure reliability rule (`REL-EVENTBRIDGE-DELIVERY-001`).

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{Edge, Node};

use crate::autofix::{serverless_fixes, AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    Confidence, FindingSeverity, FindingStatus, RuleDefinition, WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_eventbridge, is_eventbridge_bare_bus, meta_u64, rule_def, SingleElementFinding,
};
use crate::rules::reliability::{check_meta_configured, edge_mentions_dlq};
use crate::rules::{
    AutoFixEligibilityContext, Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule,
};

pub(crate) fn eventbridge_has_known_target(
    node: &Node,
    edges: &[Edge],
    nodes_by_id: &BTreeMap<&str, &Node>,
    catalog: &CatalogRegistry,
) -> bool {
    let meta_target =
        check_meta_configured(&node.metadata, &["target_id", "target_arn", "targets"])
            .unwrap_or(false);
    let edge_target = edges.iter().any(|e| {
        e.from == node.id && !edge_mentions_dlq(e, nodes_by_id.get(e.to.as_str()).copied(), catalog)
    });
    meta_target || edge_target
}

#[derive(Debug, Default, Clone, Copy)]
pub struct EventBridgeDeliveryRule;

impl WellArchitectedRule for EventBridgeDeliveryRule {
    fn id(&self) -> &'static str {
        "REL-EVENTBRIDGE-DELIVERY-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Reliability
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "EventBridge rules should configure target delivery retry policy and DLQ",
            "EventBridge target delivery retry/DLQ handles invocation delivery failures separately from Lambda internal execution failure; target must be known to preview remediation.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.canonical.pages.iter().any(|page| {
            page.topology.nodes.iter().any(|n| {
                let has_out = page.topology.edges.iter().any(|e| e.from == n.id);
                is_eventbridge(n, ctx.catalog) && !is_eventbridge_bare_bus(n, has_out, ctx.catalog)
            })
        })
    }

    fn supports_autofix(&self) -> bool {
        true
    }

    fn can_autofix(&self, ctx: &AutoFixEligibilityContext<'_>) -> bool {
        ctx.target_node.is_some_and(|n| {
            serverless_fixes::can_fix_eventbridge_delivery(ctx.doc, ctx.finding, n, ctx.catalog)
        })
    }

    fn autofix(
        &self,
        ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        Some(serverless_fixes::fix_eventbridge_delivery_failure(ctx))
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

            for n in &page.topology.nodes {
                let has_out = edges.iter().any(|e| e.from == n.id);
                if !is_eventbridge(n, ctx.catalog)
                    || is_eventbridge_bare_bus(n, has_out, ctx.catalog)
                {
                    continue;
                }
                if !eventbridge_has_known_target(n, edges, &nodes_by_id, ctx.catalog) {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::Unknown,
                            status: FindingStatus::Unknown,
                            confidence: Confidence::Low,
                            element_id: &n.id,
                            title: format!("EventBridge '{}' target is unknown", n.label),
                            rationale: "Cannot verify EventBridge delivery retry policy or target DLQ without a known target.",
                            field: "metadata.targets",
                            observed: "<missing target>".to_string(),
                            expected: "known target with delivery retry_policy and dead_letter_config",
                            remediation_step: "Connect EventBridge rule to its target or record targets metadata before configuring delivery DLQ.",
                            iac_hint: None,
                        }
                        .build(ctx.topology_fingerprint),
                    );
                    continue;
                }

                let dlq_meta = check_meta_configured(
                    &n.metadata,
                    &[
                        "delivery_dlq_arn",
                        "target_dlq_arn",
                        "dead_letter_config",
                        "delivery_dlq_id",
                        "has_delivery_dlq",
                        "dlq_arn",
                    ],
                );
                let edge_dlq = edges.iter().any(|e| {
                    e.from == n.id
                        && edge_mentions_dlq(
                            e,
                            nodes_by_id.get(e.to.as_str()).copied(),
                            ctx.catalog,
                        )
                });
                let retry_meta =
                    check_meta_configured(&n.metadata, &["retry_policy", "maximum_retry_attempts"])
                        .or_else(|| {
                            meta_u64(&n.metadata, &["maximum_retry_attempts"]).map(|n| n > 0)
                        });

                let dlq_ok = dlq_meta == Some(true) || edge_dlq;
                let retry_ok = retry_meta == Some(true);

                if dlq_ok && retry_ok {
                    continue;
                }

                let explicit_absence = dlq_meta == Some(false)
                    || retry_meta == Some(false)
                    || (dlq_ok && retry_meta.is_none())
                    || (retry_ok && dlq_meta.is_none() && !edge_dlq)
                    || n.metadata.contains_key("targets");

                if explicit_absence {
                    out.push(
                        SingleElementFinding {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::Medium,
                            status: FindingStatus::Open,
                            confidence: Confidence::High,
                            element_id: &n.id,
                            title: format!(
                                "EventBridge '{}' lacks complete delivery retry/DLQ configuration",
                                n.label
                            ),
                            rationale: "EventBridge delivery retry/DLQ protects against target invocation delivery failures (distinct from Lambda internal handler errors after delivery).",
                            field: "metadata.dead_letter_config / metadata.retry_policy",
                            observed: format!("delivery_dlq={dlq_ok}, retry_policy={retry_ok}"),
                            expected: "configured delivery DLQ (SQS) and retry_policy",
                            remediation_step: "Configure EventBridge target dead_letter_config and retry_policy (note: does not replace Lambda internal failure handling).",
                            iac_hint: Some("dead_letter_config + retry_policy on aws_cloudwatch_event_target"),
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
                            title: format!(
                                "EventBridge '{}' delivery retry/DLQ posture is unknown",
                                n.label
                            ),
                            rationale: "EventBridge target is connected, but delivery retry_policy and dead_letter_config metadata are unspecified (distinct from Lambda internal DLQ).",
                            field: "metadata.dead_letter_config",
                            observed: "<missing>".to_string(),
                            expected: "explicit delivery dead_letter_config and retry_policy",
                            remediation_step: "Document target dead_letter_config and retry_policy on the EventBridge rule/target.",
                            iac_hint: None,
                        }
                        .build(ctx.topology_fingerprint),
                    );
                }
            }
        }
    }
}
