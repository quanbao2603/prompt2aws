//! Cost Optimization pillar rules (`COST-*`).

use std::collections::BTreeMap;

use p2a_schema::Node;

use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{is_nat, FindingDraft};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

#[derive(Debug, Default, Clone, Copy)]
pub struct NatGatewayCountRule;

impl WellArchitectedRule for NatGatewayCountRule {
    fn id(&self) -> &'static str {
        "COST-NAT-GATEWAY-COUNT-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::CostOptimization
    }

    fn definition(&self) -> RuleDefinition {
        RuleDefinition {
            rule_id: self.id().to_string(),
            version: "1.0".to_string(),
            pillar: self.pillar(),
            default_severity: FindingSeverity::Medium,
            title: "Review NAT Gateway count and VPC Gateway Endpoints".to_string(),
            description: "Multiple NAT Gateways incur hourly + per-GB processing charges; add S3/DynamoDB VPC Endpoints to reduce egress cost.".to_string(),
            guardrail: false,
        }
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        let nat_nodes: Vec<&Node> = ctx
            .all_nodes
            .iter()
            .filter(|(_, n)| is_nat(n))
            .map(|(_, n)| *n)
            .collect();
        if nat_nodes.len() >= 2 {
            let affected: Vec<String> = nat_nodes.iter().map(|n| n.id.clone()).collect();
            out.push(
                FindingDraft {
                    rule_id: self.id(),
                    pillar: self.pillar(),
                    severity: FindingSeverity::Medium,
                    status: FindingStatus::Open,
                    affected_ids: affected,
                    title: format!(
                        "{} NAT Gateways detected — verify VPC Gateway Endpoints",
                        nat_nodes.len()
                    ),
                    rationale: "NAT Gateways charge hourly + per-GB processed; S3/DynamoDB Gateway Endpoints eliminate NAT processing fees for AWS traffic.".to_string(),
                    evidence: vec![FindingEvidence {
                        element_id: nat_nodes[0].id.clone(),
                        field: "nat_gateway_count".to_string(),
                        observed: format!("{} NAT Gateways", nat_nodes.len()),
                        expected: "Pair with free S3/DynamoDB VPC Gateway Endpoints".to_string(),
                    }],
                    remediation: vec![RemediationStep {
                        step: "Add S3 and DynamoDB VPC Gateway Endpoints to bypass NAT Gateway data processing charges.".to_string(),
                        target_id: None,
                        iac_hint: Some("aws_vpc_endpoint (vpc_endpoint_type = \"Gateway\")".to_string()),
                    }],
                    confidence: Confidence::Medium,
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct IdleResourceRule;

impl WellArchitectedRule for IdleResourceRule {
    fn id(&self) -> &'static str {
        "COST-IDLE-RESOURCE-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::CostOptimization
    }

    fn definition(&self) -> RuleDefinition {
        RuleDefinition {
            rule_id: self.id().to_string(),
            version: "1.0".to_string(),
            pillar: self.pillar(),
            default_severity: FindingSeverity::Low,
            title: "Disconnected or isolated AWS resources may incur idle cost".to_string(),
            description:
                "Resources with zero inbound/outbound architecture edges should be verified for active usage."
                    .to_string(),
            guardrail: false,
        }
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            if page.topology.nodes.len() <= 1 {
                continue;
            }
            let mut degree: BTreeMap<&str, usize> = BTreeMap::new();
            for e in &page.topology.edges {
                *degree.entry(e.from.as_str()).or_insert(0) += 1;
                *degree.entry(e.to.as_str()).or_insert(0) += 1;
            }
            let isolated: Vec<String> = page
                .topology
                .nodes
                .iter()
                .filter(|n| degree.get(n.id.as_str()).copied().unwrap_or(0) == 0)
                .map(|n| n.id.clone())
                .collect();
            if !isolated.is_empty() {
                let evidence = isolated
                    .iter()
                    .map(|id| FindingEvidence {
                        element_id: id.clone(),
                        field: "topology.edges".to_string(),
                        observed: "degree = 0".to_string(),
                        expected: "connected via semantic edge or removed if unused".to_string(),
                    })
                    .collect();
                out.push(
                    FindingDraft {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Low,
                        status: FindingStatus::Open,
                        title: format!(
                            "{} isolated node(s) have zero architecture edges",
                            isolated.len()
                        ),
                        affected_ids: isolated,
                        rationale:
                            "Unconnected resources may represent idle or orphaned cloud spend."
                                .to_string(),
                        evidence,
                        remediation: vec![RemediationStep {
                            step: "Connect active services with edges or decommission unused resources."
                                .to_string(),
                            target_id: None,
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

#[derive(Debug, Default, Clone, Copy)]
pub struct BudgetExceededRule;

impl WellArchitectedRule for BudgetExceededRule {
    fn id(&self) -> &'static str {
        "COST-BUDGET-EXCEEDED-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::CostOptimization
    }

    fn definition(&self) -> RuleDefinition {
        RuleDefinition {
            rule_id: self.id().to_string(),
            version: "1.0".to_string(),
            pillar: self.pillar(),
            default_severity: FindingSeverity::High,
            title: "Estimated monthly AWS cost exceeds configured budget ceiling".to_string(),
            description:
                "Architecture estimated monthly spend exceeds the team's monthly budget guardrail."
                    .to_string(),
            guardrail: true,
        }
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        if let (Some(budget), Some(est)) = (
            ctx.options.monthly_budget_usd,
            ctx.options.estimated_monthly_usd,
        ) {
            if est > budget {
                out.push(
                    FindingDraft {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::High,
                        status: FindingStatus::Open,
                        affected_ids: vec![ctx.canonical.meta.id.clone()],
                        title: format!(
                            "Estimated monthly cost (${est:.2}) exceeds budget (${budget:.2})"
                        ),
                        rationale:
                            "Workload cost estimate breaches the configured monthly budget ceiling."
                                .to_string(),
                        evidence: vec![FindingEvidence {
                            element_id: ctx.canonical.meta.id.clone(),
                            field: "pricing.total_monthly_usd_est".to_string(),
                            observed: format!("${est:.2}/mo"),
                            expected: format!("<= ${budget:.2}/mo"),
                        }],
                        remediation: vec![RemediationStep {
                            step: "Right-size compute/database tiers, leverage Graviton/Spot, or adjust budget policy.".to_string(),
                            target_id: None,
                            iac_hint: None,
                        }],
                        confidence: Confidence::High,
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct UnknownPricingRule;

impl WellArchitectedRule for UnknownPricingRule {
    fn id(&self) -> &'static str {
        "COST-UNKNOWN-PRICING-001"
    }

    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::CostOptimization
    }

    fn definition(&self) -> RuleDefinition {
        RuleDefinition {
            rule_id: self.id().to_string(),
            version: "1.0".to_string(),
            pillar: self.pillar(),
            default_severity: FindingSeverity::Unknown,
            title: "Some resources have unknown pricing (never assumed as $0)".to_string(),
            description: "Resources missing pricing catalog coverage must be reported as unknown rather than zero cost.".to_string(),
            guardrail: false,
        }
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        if ctx.options.unpriced_node_ids.is_empty() {
            return;
        }
        let mut affected = ctx.options.unpriced_node_ids.clone();
        affected.sort();
        affected.dedup();
        let evidence = affected
            .iter()
            .map(|id| FindingEvidence {
                element_id: id.clone(),
                field: "pricing.sku".to_string(),
                observed: "<unpriced>".to_string(),
                expected: "explicit pricing SKU or online AWS Price List quote".to_string(),
            })
            .collect();
        out.push(
            FindingDraft {
                rule_id: self.id(),
                pillar: self.pillar(),
                severity: FindingSeverity::Unknown,
                status: FindingStatus::Unknown,
                title: format!("{} resource(s) have unknown pricing coverage", affected.len()),
                affected_ids: affected,
                rationale: "Unknown pricing is never assumed to be $0/mo; review pricing assumptions explicitly.".to_string(),
                evidence,
                remediation: vec![RemediationStep {
                    step: "Attach node pricing SKU/usage_profile metadata or run online AWS Price List comparison.".to_string(),
                    target_id: None,
                    iac_hint: None,
                }],
                confidence: Confidence::Medium,
            }
            .build(ctx.topology_fingerprint),
        );
    }
}
