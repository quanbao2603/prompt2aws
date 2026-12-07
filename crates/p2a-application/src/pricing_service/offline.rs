//! Offline AWS cost estimation and before/after cost delta computation.

use std::collections::BTreeMap;

use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};

use super::{
    round2, CostDeltaReport, NodeCostLine, PricingEstimateOptions, PricingReport,
    OFFLINE_PRICE_SNAPSHOT_DATE, OFFLINE_PRICE_TTL_DAYS, PRICING_ENGINE_VERSION,
};
use crate::ApplicationError;

/// Computes before/after monthly cost delta between two canonical documents without mutating either.
pub fn compute_cost_delta(
    before_doc: &ArchitectureDocument,
    proposed_doc: &ArchitectureDocument,
    region_override: Option<&str>,
) -> Result<CostDeltaReport, ApplicationError> {
    compute_cost_delta_with_options(
        before_doc,
        proposed_doc,
        &PricingEstimateOptions {
            region: region_override.map(str::to_string),
            ..Default::default()
        },
    )
}

/// Computes before/after monthly cost delta applying identical `PricingEstimateOptions`
/// (`--page`, `--what-if`, `--region`) to both baseline and comparison documents (`CLI-5`).
pub fn compute_cost_delta_with_options(
    before_doc: &ArchitectureDocument,
    proposed_doc: &ArchitectureDocument,
    options: &PricingEstimateOptions,
) -> Result<CostDeltaReport, ApplicationError> {
    let before = estimate_offline_for_page(before_doc, options)?;
    let proposed = estimate_offline_for_page(proposed_doc, options)?;
    let delta =
        ((proposed.total_monthly_usd_est - before.total_monthly_usd_est) * 100.0).round() / 100.0;
    let pct = if before.total_monthly_usd_est > 0.0 {
        ((delta / before.total_monthly_usd_est) * 1000.0).round() / 10.0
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

/// Estimates monthly AWS cost offline from a canonical document without modifying it.
pub fn estimate_architecture_cost_offline(
    doc: &ArchitectureDocument,
    region_override: Option<&str>,
) -> Result<PricingReport, ApplicationError> {
    estimate_offline_for_page(
        doc,
        &PricingEstimateOptions {
            region: region_override.map(str::to_string),
            ..Default::default()
        },
    )
}

/// Page-aware and RAM-only What-If offline AWS cost estimator (`WL-5` / 5B).
pub fn estimate_offline_for_page(
    doc: &ArchitectureDocument,
    options: &PricingEstimateOptions,
) -> Result<PricingReport, ApplicationError> {
    for (node_id, ov) in &options.what_if_overrides {
        if let Some(q) = ov.quantity {
            if !q.is_finite() || !(0.0..=1_000_000.0).contains(&q) {
                return Err(ApplicationError::InvalidInput {
                    code: "PRICING_INVALID_QUANTITY",
                    message: format!(
                        "invalid pricing quantity '{q}' for node '{node_id}': must be finite within 0..=1000000"
                    ),
                });
            }
        }
    }
    let canonical = canonicalize_document(doc);
    let topo_fp = fingerprint_topology(&canonical)?;
    let requested_page = options
        .page_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let target_page = match requested_page {
        Some(pid) => Some(
            canonical
                .pages
                .iter()
                .find(|p| p.id == pid)
                .ok_or_else(|| ApplicationError::PageNotFound {
                    page_id: pid.to_string(),
                })?,
        ),
        None => canonical.pages.first(),
    };

    let region = options
        .region
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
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
        "us-west-1" => 1.05,
        "eu-west-1" | "eu-central-1" | "eu-west-2" => 1.08,
        "ap-southeast-1" | "ap-northeast-1" | "ap-southeast-2" => 1.12,
        "ap-south-1" => 1.03,
        _ => 1.05,
    };

    let mut line_items = Vec::new();
    let mut totals_by_container: BTreeMap<String, f64> = BTreeMap::new();
    let mut unpriced_node_ids = Vec::new();
    let mut unknown_sku_node_ids = Vec::new();
    let mut total_min = 0.0f64;
    let mut total_est = 0.0f64;
    let mut total_max = 0.0f64;

    if let Some(page) = target_page {
        for node in &page.topology.nodes {
            let what_if = options.what_if_overrides.get(&node.id);
            let raw_qty = what_if
                .and_then(|o| o.quantity)
                .or_else(|| node.pricing.as_ref().and_then(|p| p.quantity));
            let qty = match raw_qty {
                Some(q) => {
                    if !q.is_finite() || q < 0.0 || q > 1_000_000.0 {
                        return Err(ApplicationError::InvalidInput {
                            code: "PRICING_INVALID_QUANTITY",
                            message: format!(
                                "invalid pricing quantity '{q}' for node '{}': must be finite within 0..=1000000",
                                node.id
                            ),
                        });
                    }
                    q
                }
                None => 1.0,
            };

            let explicit_sku = what_if
                .and_then(|o| o.sku.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    node.pricing
                        .as_ref()
                        .and_then(|p| p.sku.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                });
            let service_slug = node
                .catalog_ref
                .as_ref()
                .map(|c| c.slug.as_str())
                .unwrap_or(node.id.as_str());

            let quote = if let Some(sku) = explicit_sku {
                if let Some(found) = lookup_sku_unit_price_usd(sku) {
                    Some((sku.to_string(), found))
                } else {
                    unknown_sku_node_ids.push(node.id.clone());
                    continue;
                }
            } else {
                baseline_unit_price_usd(service_slug).map(|found| (service_slug.to_string(), found))
            };

            if let Some((service_key, (min_u, est_u, max_u, assumption))) = quote {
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
                    service_key,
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
        unknown_sku_node_ids,
    })
}

fn lookup_sku_unit_price_usd(sku: &str) -> Option<(f64, f64, f64, &'static str)> {
    match sku.trim().to_ascii_lowercase().as_str() {
        "t3.micro" => Some((6.5, 7.6, 9.5, "EC2 t3.micro On-Demand 730h")),
        "t3.small" => Some((13.0, 15.2, 19.0, "EC2 t3.small On-Demand 730h")),
        "t3.medium" => Some((25.0, 30.4, 38.0, "EC2 t3.medium On-Demand 730h")),
        "t3.large" => Some((50.0, 60.8, 76.0, "EC2 t3.large On-Demand 730h")),
        "m6i.large" => Some((60.0, 70.1, 88.0, "EC2 m6i.large On-Demand 730h")),
        "m6i.xlarge" => Some((120.0, 140.2, 175.0, "EC2 m6i.xlarge On-Demand 730h")),
        "c6i.large" => Some((52.0, 62.1, 78.0, "EC2 c6i.large On-Demand 730h")),
        "db.t4g.micro" => Some((10.0, 12.4, 18.0, "RDS db.t4g.micro Single-AZ 730h")),
        "db.t4g.small" => Some((20.0, 24.8, 35.0, "RDS db.t4g.small Single-AZ 730h")),
        "db.t4g.medium" => Some((42.0, 49.6, 98.0, "RDS db.t4g.medium 730h + storage")),
        "db.r6g.large" => Some((140.0, 175.2, 340.0, "RDS db.r6g.large 730h + storage")),
        "db.r6g.xlarge" => Some((280.0, 350.4, 680.0, "RDS db.r6g.xlarge 730h + storage")),
        "cache.t4g.micro" => Some((10.0, 11.7, 16.0, "ElastiCache cache.t4g.micro 730h")),
        "cache.t4g.medium" => Some((36.0, 46.7, 65.0, "ElastiCache cache.t4g.medium 730h")),
        "cache.r6g.large" => Some((115.0, 138.0, 190.0, "ElastiCache cache.r6g.large 730h")),
        "nat-gateway" | "nat" => Some((32.85, 45.0, 120.0, "NAT Gateway + data processing")),
        "alb" | "nlb" | "load-balancer" => Some((16.4, 28.0, 75.0, "ALB/NLB + LCU baseline")),
        "lambda" | "lambda-512mb" => Some((0.0, 8.5, 45.0, "5M requests @ 512 MB / 200 ms")),
        "lambda-128mb" => Some((0.0, 2.5, 15.0, "5M requests @ 128 MB / 200 ms")),
        "lambda-1024mb" => Some((0.0, 17.0, 90.0, "5M requests @ 1024 MB / 200 ms")),
        "s3-standard" | "s3" => Some((1.5, 12.0, 60.0, "500 GB S3 Standard + requests")),
        "s3-ia" => Some((0.8, 6.8, 35.0, "500 GB S3 Standard-IA + retrievals")),
        "s3-glacier" => Some((0.3, 2.2, 12.0, "500 GB S3 Glacier Instant/Flexible")),
        "dynamodb-ondemand" => Some((2.0, 18.0, 90.0, "DynamoDB On-Demand RCU/WCU")),
        "dynamodb-provisioned" => Some((5.0, 14.0, 60.0, "DynamoDB Provisioned capacity")),
        "t3.medium.search" => Some((45.0, 54.0, 120.0, "OpenSearch t3.medium.search + EBS")),
        "m6g.large.search" => Some((85.0, 102.0, 220.0, "OpenSearch m6g.large.search + EBS")),
        _ => None,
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
