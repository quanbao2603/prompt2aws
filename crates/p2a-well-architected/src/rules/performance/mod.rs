//! Performance Efficiency rules (`PERF-*`, `CORE-P1-4`).
//!
//! Note: Sustainability (`SUS-*`), Reliability (`REL-*`), and Security (`SEC-*`) rules previously
//! defined under `posture.rs` now live in their canonical pillar modules; compatibility `pub use`
//! re-exports are preserved below.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::Node;

use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_cache_or_queue, is_compute_caller, is_dynamodb, is_nat, is_relational_db, is_s3,
    is_vpc_endpoint, meta_bool, rule_def, FindingDraft, SingleElementFinding,
};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

pub use crate::rules::reliability::DynamoDbPitrRule;
pub use crate::rules::security::{EdgeWafAttachmentRule, KmsKeyRotationRule};
pub use crate::rules::sustainability::{GravitonRightSizingRule, S3LifecyclePolicyRule};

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
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Synchronous bottleneck or uncached Compute->DB path without caching/queue decoupling",
            "Nodes with >= 4 synchronous inbound edges or Compute->DB paths lacking path-level ElastiCache/SQS decoupling risk tail-latency spikes.",
            false,
        )
    }

    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            let by_id: BTreeMap<&str, &Node> = page
                .topology
                .nodes
                .iter()
                .map(|n| (n.id.as_str(), n))
                .collect();
            let mut inbound: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            let mut outbound: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            for e in &page.topology.edges {
                inbound
                    .entry(e.to.as_str())
                    .or_default()
                    .push(e.from.as_str());
                outbound
                    .entry(e.from.as_str())
                    .or_default()
                    .push(e.to.as_str());
            }
            let mut flagged: BTreeSet<&str> = BTreeSet::new();
            for n in &page.topology.nodes {
                let callers = inbound.get(n.id.as_str()).map(Vec::as_slice).unwrap_or(&[]);
                let inc = callers.len();
                let path_decoupled =
                    callers.iter().any(|c| {
                        by_id
                            .get(c)
                            .copied()
                            .is_some_and(|peer| is_cache_or_queue(peer, ctx.catalog))
                    }) || outbound.get(n.id.as_str()).into_iter().flatten().any(|t| {
                        by_id
                            .get(t)
                            .copied()
                            .is_some_and(|peer| is_cache_or_queue(peer, ctx.catalog))
                    });
                if inc >= 4 && !is_cache_or_queue(n, ctx.catalog) && !path_decoupled {
                    flagged.insert(n.id.as_str());
                    out.push(
                        FindingDraft {
                            rule_id: self.id(),
                            pillar: self.pillar(),
                            severity: FindingSeverity::Medium,
                            status: FindingStatus::Open,
                            affected_ids: vec![n.id.clone()],
                            title: format!("Node '{}' has high synchronous fan-in ({inc} edges)", n.label),
                            rationale: "High synchronous fan-in without path-level caching or queue decoupling increases tail latency under burst load.".to_string(),
                            evidence: vec![FindingEvidence {
                                element_id: n.id.clone(),
                                field: "inbound_edges".to_string(),
                                observed: format!("{inc} inbound edges; path_decoupling=false"),
                                expected: "ElastiCache/CloudFront caching or SQS/EventBridge decoupling on path".to_string(),
                            }],
                            remediation: vec![RemediationStep {
                                step: "Introduce Amazon ElastiCache on the read path or SQS/EventBridge for asynchronous fan-in.".to_string(),
                                target_id: Some(n.id.clone()),
                                iac_hint: None,
                            }],
                            confidence: Confidence::Medium,
                        }
                        .build(ctx.topology_fingerprint),
                    );
                }
            }
            for e in &page.topology.edges {
                let (Some(src), Some(dst)) = (
                    by_id.get(e.from.as_str()).copied(),
                    by_id.get(e.to.as_str()).copied(),
                ) else {
                    continue;
                };
                if is_compute_caller(src, ctx.catalog)
                    && is_relational_db(dst, ctx.catalog)
                    && !flagged.contains(dst.id.as_str())
                {
                    let has_cache =
                        outbound
                            .get(src.id.as_str())
                            .into_iter()
                            .flatten()
                            .any(|tid| {
                                by_id.get(tid).copied().is_some_and(|p| {
                                    ctx.catalog.node_has_classification(p, "elasticache")
                                })
                            });
                    if !has_cache && meta_bool(&dst.metadata, &["read_cache_enabled"]) != Some(true)
                    {
                        flagged.insert(dst.id.as_str());
                        out.push(
                            SingleElementFinding {
                                rule_id: self.id(),
                                pillar: self.pillar(),
                                severity: FindingSeverity::Medium,
                                status: FindingStatus::Open,
                                confidence: Confidence::Low,
                                element_id: &dst.id,
                                title: format!("Compute '{}' -> DB '{}' path lacks read cache (ElastiCache)", src.label, dst.label),
                                rationale: "Direct synchronous Compute->DB paths without read caching amplify database load and tail latency.",
                                field: "topology.edges",
                                observed: format!("{} -> {} without ElastiCache on path", src.id, dst.id),
                                expected: "ElastiCache read-aside cache or read_cache_enabled=true",
                                remediation_step: "Evaluate Amazon ElastiCache (Redis/Valkey) in front of relational databases for hot reads.",
                                iac_hint: Some("aws_elasticache_replication_group"),
                            }
                            .build(ctx.topology_fingerprint),
                        );
                    }
                }
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct VpcGatewayEndpointRule;

impl WellArchitectedRule for VpcGatewayEndpointRule {
    fn id(&self) -> &'static str {
        "PERF-VPC-ENDPOINT-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::PerformanceEfficiency
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Medium,
            "Use VPC Gateway Endpoints for S3 and DynamoDB when NAT Gateways are present",
            "Private workloads accessing S3 or DynamoDB via NAT Gateway incur unnecessary latency and per-GB NAT fees instead of free VPC Gateway Endpoints.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.canonical.pages.iter().any(|p| {
            p.topology.nodes.iter().any(|n| is_nat(n, ctx.catalog))
                && p.topology
                    .nodes
                    .iter()
                    .any(|n| is_s3(n, ctx.catalog) || is_dynamodb(n, ctx.catalog))
        })
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for page in &ctx.canonical.pages {
            if !page.topology.nodes.iter().any(|n| is_nat(n, ctx.catalog)) {
                continue;
            }
            let has_vpce = page
                .topology
                .nodes
                .iter()
                .any(|n| is_vpc_endpoint(n, ctx.catalog));
            for n in page
                .topology
                .nodes
                .iter()
                .filter(|n| is_s3(n, ctx.catalog) || is_dynamodb(n, ctx.catalog))
            {
                let explicit = meta_bool(
                    &n.metadata,
                    &["vpc_gateway_endpoint", "gateway_endpoint_enabled"],
                );
                if explicit == Some(true) || (explicit.is_none() && has_vpce) {
                    continue;
                }
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Medium,
                        status: FindingStatus::Open,
                        confidence: Confidence::Medium,
                        element_id: &n.id,
                        title: format!("'{}' lacks VPC Gateway Endpoint alongside NAT Gateway", n.label),
                        rationale: "Routing S3/DynamoDB traffic through NAT Gateways adds latency and per-GB data processing fees; Gateway Endpoints are free.",
                        field: "metadata.vpc_gateway_endpoint",
                        observed: format!("nat_present=true, vpc_endpoint={has_vpce}, explicit={explicit:?}"),
                        expected: "aws_vpc_endpoint (Gateway) or vpc_gateway_endpoint=true",
                        remediation_step: "Add an S3/DynamoDB VPC Gateway Endpoint and associate private subnet route tables.",
                        iac_hint: Some("aws_vpc_endpoint (vpc_endpoint_type = \"Gateway\")"),
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}
