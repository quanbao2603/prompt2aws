//! Performance Efficiency pillar rules (`PERF-*`).

use std::collections::BTreeMap;

use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{is_cache_or_queue, FindingDraft};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

#[derive(Debug, Default, Clone, Copy)]
pub struct SyncBottleneckRule;

impl WellArchitectedRule for SyncBottleneckRule {
    fn id(&self) -> &'static str {
        "PERF-BOTTLENECK-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::PerformanceEfficiency
    }

    fn definition(&self) -> RuleDefinition {
        RuleDefinition {
            rule_id: self.id().to_string(),
            version: "1.0".to_string(),
            pillar: self.pillar(),
            default_severity: FindingSeverity::Medium,
            title: "High fan-in synchronous bottleneck without caching or queue decoupling"
                .to_string(),
            description: "Nodes receiving >= 4 synchronous inbound edges without CloudFront/ElastiCache/SQS decoupling risk latency spikes.".to_string(),
            guardrail: false,
        }
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            let mut inbound: BTreeMap<&str, usize> = BTreeMap::new();
            for e in &page.topology.edges {
                *inbound.entry(e.to.as_str()).or_insert(0) += 1;
            }
            let has_decoupling = page.topology.nodes.iter().any(is_cache_or_queue);

            for n in &page.topology.nodes {
                let inc = inbound.get(n.id.as_str()).copied().unwrap_or(0);
                if inc >= 4 && !is_cache_or_queue(n) && !has_decoupling {
                    out.push(
                        FindingDraft {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::Medium,
                            status: FindingStatus::Open,
                            affected_ids: vec![n.id.clone()],
                            title: format!(
                                "Node '{}' has high synchronous fan-in ({inc} edges)",
                                n.label
                            ),
                            rationale: "High synchronous fan-in without caching or queue decoupling increases tail latency under burst load.".to_string(),
                            evidence: vec![FindingEvidence {
                                element_id: n.id.clone(),
                                field: "inbound_edges".to_string(),
                                observed: format!("{inc} inbound edges; decoupling=false"),
                                expected: "ElastiCache/CloudFront caching or SQS/EventBridge decoupling".to_string(),
                            }],
                            remediation: vec![RemediationStep {
                                step: "Introduce Amazon ElastiCache for read caching or SQS/EventBridge for asynchronous fan-in.".to_string(),
                                target_id: Some(n.id.clone()),
                                iac_hint: None,
                            }],
                            confidence: Confidence::Medium,
                        }
                        .build(ctx.topology_fingerprint),
                    );
                }
            }
        }
    }
}
