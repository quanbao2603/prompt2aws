//! Public pricing catalog metadata builder (`GET /api/v1/pricing/catalog`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::rates::{
    compute_price_table_hash, embedded_snapshot_date, lookup_sku_unit_price_usd, table,
    BillingModel,
};

/// Public metadata for `GET /api/v1/pricing/catalog` (dynamic SKU hints + snapshot provenance).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingCatalogMetadata {
    pub publication_date: String,
    pub price_table_hash: String,
    pub regions: Vec<String>,
    pub sku_hints: BTreeMap<String, Vec<String>>,
    pub snapshot_source: String,
}

/// Builds public pricing catalog metadata (regions, dynamic SKU hints, snapshot provenance) for Web/CLI.
pub fn catalog_metadata(
    bulk_snapshot: Option<&p2a_ports::BulkPricingSnapshotData>,
) -> PricingCatalogMetadata {
    let mut sku_hints: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut regions: Vec<String> = Vec::new();
    let mut snapshot_source = format!("embedded_official_snapshot:{}", embedded_snapshot_date());
    let publication_date = bulk_snapshot
        .map(|s| s.publication_date.clone())
        .unwrap_or_else(|| embedded_snapshot_date().to_string());

    if let Some(snap) = bulk_snapshot {
        snapshot_source = format!("aws_bulk_snapshot:{}", snap.content_hash);
        for region in snap.region_rates.keys() {
            regions.push(region.clone());
        }
    }
    if let Some(t) = table() {
        for region in t.region_multipliers.keys() {
            if !regions.contains(region) {
                regions.push(region.clone());
            }
        }
        for svc in &t.services {
            if svc.billing_model == BillingModel::Free {
                continue;
            }
            let hints = sku_hints.entry(svc.id.clone()).or_default();
            let default_sku = svc.default_sku.trim();
            if !default_sku.is_empty() && !hints.iter().any(|h| h == default_sku) {
                hints.push(default_sku.to_string());
            }
            for a in &svc.exact_aliases {
                if let Some(sku_entry) = t
                    .skus
                    .iter()
                    .find(|sk| sk.aliases.iter().any(|alias| alias == a))
                {
                    add_sku_hints(hints, &sku_entry.aliases);
                }
            }
        }
        for hint in [
            "t3.micro",
            "t3.small",
            "t3.medium",
            "t3.large",
            "db.t4g.micro",
            "db.t3.medium",
            "db.r6g.large",
            "cache.t3.micro",
            "cache.r6g.large",
            "fargate-1vcpu-2gb",
            "lambda-128mb",
            "lambda-512mb",
            "lambda-1024mb",
        ] {
            if lookup_sku_unit_price_usd(hint).is_some() {
                let group = if hint.starts_with("db.") {
                    "rds"
                } else if hint.starts_with("cache.") {
                    "elasticache"
                } else if hint.starts_with("lambda") {
                    "lambda"
                } else if hint.starts_with("fargate") {
                    "fargate"
                } else {
                    "ec2"
                };
                let entry = sku_hints.entry(group.to_string()).or_default();
                if !entry.iter().any(|h| h == hint) {
                    entry.push(hint.to_string());
                }
            }
        }
    }
    PricingCatalogMetadata {
        publication_date,
        price_table_hash: compute_price_table_hash(),
        regions,
        sku_hints,
        snapshot_source,
    }
}

fn add_sku_hints(dst: &mut Vec<String>, aliases: &[String]) {
    for a in aliases {
        if !dst.iter().any(|h| h == a) {
            dst.push(a.clone());
        }
    }
}
