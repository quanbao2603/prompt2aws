//! Performance Efficiency, Sustainability, and companion operational rules (`PERF-*`, `SUS-*`, `CORE-P1-4`).

mod posture;

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::Node;

use crate::model::{
    Confidence, FindingEvidence, FindingSeverity, FindingStatus, RemediationStep, RuleDefinition,
    WellArchitectedPillar,
};
use crate::rules::helpers::{
    is_cache_or_queue, is_compute_caller, is_dynamodb, is_lambda, is_nat, is_rds_or_db,
    is_relational_db, is_s3, is_vpc_endpoint, meta_bool, meta_str, rule_def, FindingDraft,
    SingleElementFinding,
};
use crate::rules::{Pillar, ReviewFinding, RuleEvalContext, WellArchitectedRule};

pub use posture::{DynamoDbPitrRule, EdgeWafAttachmentRule, KmsKeyRotationRule};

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

#[derive(Debug, Default, Clone, Copy)]
pub struct GravitonRightSizingRule;

impl WellArchitectedRule for GravitonRightSizingRule {
    fn id(&self) -> &'static str {
        "SUS-GRAVITON-RIGHTSIZE-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Sustainability
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Low,
            "Prefer AWS Graviton (ARM64) instance families for compute and databases",
            "Migrating x86 compute/RDS/ElastiCache/Lambda workloads to Graviton (t4g/m7g/c7g/r7g/arm64) improves energy efficiency and price-performance.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| {
            is_compute_caller(n, ctx.catalog)
                || is_rds_or_db(n, ctx.catalog)
                || is_lambda(n, ctx.catalog)
        })
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in &ctx.all_nodes {
            if !(is_compute_caller(n, ctx.catalog)
                || is_rds_or_db(n, ctx.catalog)
                || is_lambda(n, ctx.catalog))
            {
                continue;
            }
            let sku = n
                .pricing
                .as_ref()
                .and_then(|p| p.sku.as_deref())
                .or_else(|| {
                    meta_str(
                        &n.metadata,
                        &[
                            "instance_type",
                            "instance_class",
                            "architecture",
                            "runtime_architecture",
                        ],
                    )
                })
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let graviton = meta_bool(&n.metadata, &["graviton", "arm64"]);
            if graviton == Some(true)
                || ["4g", "6g", "7g", "8g", "arm64"]
                    .iter()
                    .any(|g| sku.contains(g))
            {
                continue;
            }
            if graviton == Some(false)
                || [
                    "t3.", "t3a.", "m5.", "m6i.", "c5.", "c6i.", "r5.", "r6i.", "x86_64",
                ]
                .iter()
                .any(|x| sku.contains(x))
            {
                out.push(
                    SingleElementFinding {
                        rule_id: self.id(),
                        pillar: self.pillar(),
                        severity: FindingSeverity::Low,
                        status: FindingStatus::Open,
                        confidence: Confidence::Medium,
                        element_id: &n.id,
                        title: format!("'{}' uses x86 compute instead of Graviton/ARM64", n.label),
                        rationale: "AWS Graviton processors deliver up to 40% better price-performance and lower energy consumption per vCPU.",
                        field: "pricing.sku",
                        observed: if sku.is_empty() {
                            "graviton=false".to_string()
                        } else {
                            sku
                        },
                        expected: "Graviton instance family (t4g/m7g/c7g/r7g/db.t4g/arm64)",
                        remediation_step: "Right-size to Graviton equivalents (e.g. t4g/m7g/c7g or Lambda arm64).",
                        iac_hint: Some("instance_type = \"t4g.medium\" / architectures = [\"arm64\"]"),
                    }
                    .build(ctx.topology_fingerprint),
                );
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct S3LifecyclePolicyRule;

impl WellArchitectedRule for S3LifecyclePolicyRule {
    fn id(&self) -> &'static str {
        "SUS-S3-LIFECYCLE-001"
    }
    fn pillar(&self) -> Pillar {
        WellArchitectedPillar::Sustainability
    }
    fn definition(&self) -> RuleDefinition {
        rule_def(
            self.id(),
            self.pillar(),
            FindingSeverity::Low,
            "S3 buckets should configure lifecycle transition or expiration policies",
            "S3 Lifecycle or Intelligent-Tiering rules reduce unnecessary storage footprint and long-term carbon/cost waste.",
            false,
        )
    }
    fn is_applicable(&self, ctx: &RuleEvalContext<'_>) -> bool {
        ctx.all_nodes.iter().any(|(_, n)| is_s3(n, ctx.catalog))
    }
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>) {
        for (_, n) in ctx.all_nodes.iter().filter(|(_, n)| is_s3(n, ctx.catalog)) {
            let enabled = meta_bool(
                &n.metadata,
                &[
                    "lifecycle_enabled",
                    "lifecycle_policy",
                    "intelligent_tiering",
                ],
            );
            let has_rule = n.metadata.contains_key("lifecycle_rule")
                || n.metadata.contains_key("lifecycle_rules")
                || n.metadata.contains_key("expiration_days");
            if enabled == Some(true) || has_rule {
                continue;
            }
            let (status, severity, conf, obs, suffix) = if enabled == Some(false) {
                (
                    FindingStatus::Open,
                    FindingSeverity::Low,
                    Confidence::High,
                    "lifecycle_enabled=false",
                    "disabled",
                )
            } else {
                (
                    FindingStatus::Unknown,
                    FindingSeverity::Unknown,
                    Confidence::Low,
                    "<missing>",
                    "unspecified",
                )
            };
            out.push(
                SingleElementFinding {
                    rule_id: self.id(),
                    pillar: self.pillar(),
                    severity,
                    status,
                    confidence: conf,
                    element_id: &n.id,
                    title: format!("S3 bucket '{}' lifecycle policy is {suffix}", n.label),
                    rationale: "Without S3 lifecycle transitions or expirations, cold objects and incomplete multipart uploads accumulate indefinitely.",
                    field: "metadata.lifecycle_enabled",
                    observed: obs.to_string(),
                    expected: "lifecycle_enabled=true or lifecycle_rule configured",
                    remediation_step: "Configure aws_s3_bucket_lifecycle_configuration to transition cold objects or expire stale versions.",
                    iac_hint: Some("aws_s3_bucket_lifecycle_configuration"),
                }
                .build(ctx.topology_fingerprint),
            );
        }
    }
}
