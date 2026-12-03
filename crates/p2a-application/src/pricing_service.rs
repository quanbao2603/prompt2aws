//! Offline AWS cost estimator with snapshot provenance and transparent unpriced reporting (`phase-8` §2.2).
//!
//! Pure & WASM-compatible; runtime output only (never mutates `.p2a.yaml`).

use std::collections::BTreeMap;

use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};
use serde::{Deserialize, Serialize};

pub const PRICING_ENGINE_VERSION: &str = "p2a-pricing/1";
pub const OFFLINE_PRICE_SNAPSHOT_DATE: &str = "2026-12-01";
pub const OFFLINE_PRICE_TTL_DAYS: u32 = 30;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PricingDiscrepancy {
    pub baseline_source: String,
    pub comparison_source: String,
    pub delta_monthly_usd_est: f64,
    pub delta_pct: f64,
}

/// Before/after monthly cost delta for topology patch previews (§5 B1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostDeltaReport {
    pub before_estimate: PricingReport,
    pub proposed_estimate: PricingReport,
    pub delta_monthly_usd: f64,
    pub percentage_delta: f64,
    pub assumptions_changed: Vec<String>,
}

/// Computes before/after monthly cost delta between two canonical documents without mutating either.
pub fn compute_cost_delta(
    before_doc: &ArchitectureDocument,
    proposed_doc: &ArchitectureDocument,
    region_override: Option<&str>,
) -> Result<CostDeltaReport, String> {
    let before = estimate_architecture_cost_offline(before_doc, region_override)?;
    let proposed = estimate_architecture_cost_offline(proposed_doc, region_override)?;
    let delta =
        ((proposed.total_monthly_usd_est - before.total_monthly_usd_est) * 100.0).round() / 100.0;
    let pct = if before.total_monthly_usd_est > 0.0 {
        ((delta / before.total_monthly_usd_est) * 1000.0).round() / 10.0
    } else if delta > 0.0 {
        100.0
    } else {
        0.0
    };

    let before_map: BTreeMap<&str, &NodeCostLine> = before
        .line_items
        .iter()
        .map(|l| (l.node_id.as_str(), l))
        .collect();
    let mut assumptions_changed = Vec::new();
    for line in &proposed.line_items {
        match before_map.get(line.node_id.as_str()) {
            None => assumptions_changed.push(format!(
                "+ {} ({}) +${:.2}/mo",
                line.node_id, line.service_key, line.monthly_usd_est
            )),
            Some(prev) if (prev.monthly_usd_est - line.monthly_usd_est).abs() > 0.01 => {
                assumptions_changed.push(format!(
                    "~ {} ({}): ${:.2} -> ${:.2}/mo",
                    line.node_id, line.service_key, prev.monthly_usd_est, line.monthly_usd_est
                ));
            }
            _ => {}
        }
    }
    let proposed_map: BTreeMap<&str, &NodeCostLine> = proposed
        .line_items
        .iter()
        .map(|l| (l.node_id.as_str(), l))
        .collect();
    for line in &before.line_items {
        if !proposed_map.contains_key(line.node_id.as_str()) {
            assumptions_changed.push(format!(
                "- {} ({}) -${:.2}/mo",
                line.node_id, line.service_key, line.monthly_usd_est
            ));
        }
    }

    Ok(CostDeltaReport {
        before_estimate: before,
        proposed_estimate: proposed,
        delta_monthly_usd: delta,
        percentage_delta: pct,
        assumptions_changed,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeCostLine {
    pub node_id: String,
    pub label: String,
    pub service_key: String,
    pub monthly_usd_min: f64,
    pub monthly_usd_est: f64,
    pub monthly_usd_max: f64,
    pub assumption: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PricingReport {
    pub engine_version: String,
    pub price_source: String,
    pub effective_date: String,
    pub ttl_days: u32,
    pub price_table_hash: String,
    pub confidence: String,
    pub currency: String,
    pub region: String,
    pub document_id: String,
    pub document_revision: u64,
    pub topology_fingerprint: String,
    pub line_items: Vec<NodeCostLine>,
    pub totals_by_container: BTreeMap<String, f64>,
    pub total_monthly_usd_min: f64,
    pub total_monthly_usd_est: f64,
    pub total_monthly_usd_max: f64,
    pub unpriced_node_ids: Vec<String>,
}

/// Estimates monthly AWS cost offline from a canonical document without modifying it.
pub fn estimate_architecture_cost_offline(
    doc: &ArchitectureDocument,
    region_override: Option<&str>,
) -> Result<PricingReport, String> {
    let canonical = canonicalize_document(doc);
    let topo_fp = fingerprint_topology(&canonical).map_err(|e| e.to_string())?;
    let region = region_override
        .or(canonical
            .profiles
            .pricing
            .as_ref()
            .and_then(|p| p.default_region.as_deref()))
        .or(canonical.meta.default_region.as_deref())
        .unwrap_or("us-east-1")
        .to_string();
    let currency = canonical
        .profiles
        .pricing
        .as_ref()
        .and_then(|p| p.currency.clone())
        .unwrap_or_else(|| "USD".to_string());

    let region_mult = match region.as_str() {
        "us-east-1" | "us-east-2" | "us-west-2" => 1.0,
        "eu-west-1" | "eu-central-1" => 1.08,
        "ap-southeast-1" | "ap-northeast-1" => 1.12,
        _ => 1.05,
    };

    let mut line_items = Vec::new();
    let mut totals_by_container: BTreeMap<String, f64> = BTreeMap::new();
    let mut unpriced_node_ids = Vec::new();
    let mut total_min = 0.0f64;
    let mut total_est = 0.0f64;
    let mut total_max = 0.0f64;

    if let Some(page) = canonical.pages.first() {
        for node in &page.topology.nodes {
            let key = node
                .catalog_ref
                .as_ref()
                .map(|c| c.slug.as_str())
                .unwrap_or(node.id.as_str());
            let qty = node
                .pricing
                .as_ref()
                .and_then(|p| p.quantity)
                .filter(|q| q.is_finite() && *q > 0.0)
                .unwrap_or(1.0);

            if let Some((min_u, est_u, max_u, assumption)) = baseline_unit_price_usd(key) {
                let min_v = round2(min_u * qty * region_mult);
                let est_v = round2(est_u * qty * region_mult);
                let max_v = round2(max_u * qty * region_mult);
                total_min += min_v;
                total_est += est_v;
                total_max += max_v;

                if let Some(parent) = &node.parent {
                    let entry = totals_by_container.entry(parent.clone()).or_insert(0.0);
                    *entry = round2(*entry + est_v);
                }
                line_items.push(NodeCostLine {
                    node_id: node.id.clone(),
                    label: node.label.clone(),
                    service_key: key.to_string(),
                    monthly_usd_min: min_v,
                    monthly_usd_est: est_v,
                    monthly_usd_max: max_v,
                    assumption: assumption.to_string(),
                });
            } else {
                unpriced_node_ids.push(node.id.clone());
            }
        }
    }

    let price_table_hash = {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(PRICING_ENGINE_VERSION.as_bytes());
        h.update(b"|");
        h.update(OFFLINE_PRICE_SNAPSHOT_DATE.as_bytes());
        format!("sha256:{}", hex::encode(h.finalize()))
    };

    Ok(PricingReport {
        engine_version: PRICING_ENGINE_VERSION.to_string(),
        price_source: format!("offline_snapshot:{OFFLINE_PRICE_SNAPSHOT_DATE}"),
        effective_date: OFFLINE_PRICE_SNAPSHOT_DATE.to_string(),
        ttl_days: OFFLINE_PRICE_TTL_DAYS,
        price_table_hash,
        confidence: "Estimated (offline baseline)".to_string(),
        currency,
        region,
        document_id: canonical.meta.id,
        document_revision: canonical.document_revision,
        topology_fingerprint: topo_fp,
        line_items,
        totals_by_container,
        total_monthly_usd_min: round2(total_min),
        total_monthly_usd_est: round2(total_est),
        total_monthly_usd_max: round2(total_max),
        unpriced_node_ids,
    })
}

/// Computes the cost discrepancy between an offline baseline and an online/live pricing report (`refactor.md` §4 R9).
pub fn compare_pricing_reports(
    baseline: &PricingReport,
    comparison: &PricingReport,
) -> PricingDiscrepancy {
    let delta = round2(comparison.total_monthly_usd_est - baseline.total_monthly_usd_est);
    let pct = if baseline.total_monthly_usd_est.abs() > 0.001 {
        round2((delta / baseline.total_monthly_usd_est) * 100.0)
    } else {
        0.0
    };
    PricingDiscrepancy {
        baseline_source: baseline.price_source.clone(),
        comparison_source: comparison.price_source.clone(),
        delta_monthly_usd_est: delta,
        delta_pct: pct,
    }
}

fn baseline_unit_price_usd(slug: &str) -> Option<(f64, f64, f64, &'static str)> {
    let s = slug.to_ascii_lowercase();
    if s.contains("simple-storage-service") || s == "s3" {
        Some((1.5, 12.0, 60.0, "500 GB S3 Standard + requests"))
    } else if s.contains("lambda") {
        Some((0.0, 8.5, 45.0, "5M requests @ 512 MB / 200 ms"))
    } else if s.contains("fargate") {
        Some((18.0, 42.0, 140.0, "1 vCPU / 2 GB RAM continuous"))
    } else if s.contains("elastic-container-service") || s == "ecs" {
        Some((
            0.0,
            0.0,
            0.0,
            "ECS control plane free (compute billed separately)",
        ))
    } else if s.contains("elastic-kubernetes-service") || s == "eks" {
        Some((72.0, 73.0, 75.0, "EKS control plane $0.10/hr"))
    } else if s.contains("ec2") {
        Some((15.0, 35.0, 140.0, "t3.medium On-Demand 730h"))
    } else if s.contains("rds") || s.contains("aurora") {
        Some((28.0, 95.0, 320.0, "db.t4g.medium Single/Multi-AZ + 50 GB"))
    } else if s.contains("neptune") {
        Some((
            65.0,
            180.0,
            520.0,
            "db.t4g.medium Neptune cluster + storage",
        ))
    } else if s.contains("opensearch") {
        Some((45.0, 130.0, 420.0, "t3.medium.search + EBS"))
    } else if s.contains("dynamodb") {
        Some((2.0, 18.0, 90.0, "On-demand RCU/WCU + 25 GB"))
    } else if s.contains("cloudfront") {
        Some((2.0, 25.0, 120.0, "250 GB egress + HTTPS requests"))
    } else if s.contains("waf") {
        Some((5.0, 12.0, 35.0, "1 Web ACL + managed rule groups"))
    } else if s.contains("appsync") {
        Some((4.0, 16.0, 60.0, "4M GraphQL operations"))
    } else if s.contains("cognito") {
        Some((0.0, 5.0, 50.0, "Free tier up to 50k MAU"))
    } else if s.contains("amplify") {
        Some((0.0, 10.0, 35.0, "Build minutes + hosting transfer"))
    } else if s.contains("athena") {
        Some((2.0, 15.0, 75.0, "3 TB scanned per month"))
    } else if s.contains("api-gateway") {
        Some((3.5, 14.0, 70.0, "4M HTTP/REST API calls"))
    } else if s.contains("simple-queue-service") || s == "sqs" {
        Some((0.0, 4.0, 25.0, "10M SQS requests"))
    } else if s.contains("simple-notification-service") || s == "sns" {
        Some((0.0, 3.0, 18.0, "5M SNS publishes"))
    } else if s.contains("elasticache") {
        Some((15.0, 48.0, 160.0, "cache.t4g.medium 730h"))
    } else if s.contains("nat-gateway") {
        Some((32.0, 45.0, 120.0, "1 NAT Gateway + data processing"))
    } else if s.contains("load-balancing") || s.contains("alb") || s.contains("nlb") {
        Some((18.0, 28.0, 75.0, "1 ALB/NLB + LCU baseline"))
    } else if s.contains("elastic-container-registry") || s == "ecr" {
        Some((1.0, 5.0, 20.0, "50 GB container image storage"))
    } else if s.contains("codebuild") {
        Some((0.0, 8.0, 35.0, "1,500 build minutes"))
    } else if s.contains("config") {
        Some((3.0, 15.0, 55.0, "Configuration items & rules"))
    } else if s.contains("cloudwatch") {
        Some((2.0, 18.0, 80.0, "Logs ingestion + custom metrics"))
    } else if s.contains("kms") {
        Some((1.0, 3.0, 10.0, "Customer managed KMS key"))
    } else {
        None
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
