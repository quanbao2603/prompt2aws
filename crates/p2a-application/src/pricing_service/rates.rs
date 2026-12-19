//! Unified embedded AWS pricing SSOT table (`S3-4`, `CORE-P1-4`, Wave P1 v2).
//!
//! Parses `data/pricing_table.yaml` deterministically once via read-only `OnceLock`
//! so region multipliers, offline service baselines, SKU unit prices, free/non-free
//! billing models, and online AWS Price List `ServiceCode` mappings share one SSOT.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{OFFLINE_PRICE_SNAPSHOT_DATE, PRICING_ENGINE_VERSION};

const EMBEDDED_PRICING_TABLE_YAML: &str = include_str!("../../data/pricing_table.yaml");

/// Billing model classification for a service entry (Wave P1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingModel {
    #[default]
    Standard,
    Free,
    Storage,
    Requests,
    Tokens,
    DataTransfer,
}

impl BillingModel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Free => "free",
            Self::Storage => "storage",
            Self::Requests => "requests",
            Self::Tokens => "tokens",
            Self::DataTransfer => "data_transfer",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct PricingServiceEntry {
    pub id: String,
    pub aws_service_code: String,
    pub default_sku: String,
    #[serde(default)]
    pub patterns: Vec<String>,
    #[serde(default)]
    pub exact_aliases: Vec<String>,
    pub min_usd: f64,
    pub est_usd: f64,
    pub max_usd: f64,
    pub assumption: String,
    #[serde(default)]
    pub billing_model: BillingModel,
    #[serde(default)]
    pub billing_unit: Option<String>,
    #[serde(default)]
    pub region_overrides: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct PricingSkuEntry {
    pub aliases: Vec<String>,
    pub min_usd: f64,
    pub est_usd: f64,
    pub max_usd: f64,
    pub assumption: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct PricingTable {
    #[allow(dead_code)]
    pub schema_version: u32,
    #[serde(default)]
    pub publication_date: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    pub offer_code: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    pub source_url: Option<String>,
    pub default_region_multiplier: f64,
    pub region_multipliers: BTreeMap<String, f64>,
    #[serde(default)]
    pub code_only_aliases: BTreeMap<String, String>,
    pub services: Vec<PricingServiceEntry>,
    pub skus: Vec<PricingSkuEntry>,
}

/// Public metadata for `GET /api/v1/pricing/catalog` (dynamic SKU hints + snapshot provenance).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingCatalogMetadata {
    pub publication_date: String,
    pub price_table_hash: String,
    pub regions: Vec<String>,
    pub sku_hints: BTreeMap<String, Vec<String>>,
    pub snapshot_source: String,
}

static PRICING_TABLE: OnceLock<Option<PricingTable>> = OnceLock::new();

fn table() -> Option<&'static PricingTable> {
    PRICING_TABLE
        .get_or_init(|| {
            let options = serde_saphyr::options! {
                duplicate_keys: serde_saphyr::DuplicateKeyPolicy::Error,
                strict_booleans: true,
            };
            serde_saphyr::from_str_with_options(EMBEDDED_PRICING_TABLE_YAML, options).ok()
        })
        .as_ref()
}

pub(super) fn embedded_snapshot_date() -> &'static str {
    table()
        .and_then(|t| t.publication_date.as_deref())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(OFFLINE_PRICE_SNAPSHOT_DATE)
}

pub(super) fn region_multiplier_for(region: &str) -> f64 {
    let Some(t) = table() else {
        return 1.05;
    };
    t.region_multipliers
        .get(region)
        .copied()
        .unwrap_or(t.default_region_multiplier)
}

pub(super) fn compute_price_table_hash() -> String {
    let mut h = Sha256::new();
    h.update(PRICING_ENGINE_VERSION.as_bytes());
    h.update(b"|");
    h.update(embedded_snapshot_date().as_bytes());
    if let Some(t) = table() {
        for (region, mult) in &t.region_multipliers {
            h.update(b"|reg:");
            h.update(region.as_bytes());
            h.update(b"=");
            h.update(mult.to_bits().to_le_bytes());
        }
        for sku in &t.skus {
            h.update(b"|sku:");
            for a in &sku.aliases {
                h.update(a.as_bytes());
                h.update(b",");
            }
            h.update(sku.min_usd.to_bits().to_le_bytes());
            h.update(sku.est_usd.to_bits().to_le_bytes());
            h.update(sku.max_usd.to_bits().to_le_bytes());
            h.update(sku.assumption.as_bytes());
        }
        for svc in &t.services {
            h.update(b"|base:");
            h.update(svc.id.as_bytes());
            h.update(b"|");
            h.update(svc.aws_service_code.as_bytes());
            h.update(b"|");
            h.update(svc.default_sku.as_bytes());
            h.update(b"|");
            h.update(svc.billing_model.as_str().as_bytes());
            h.update(b"|");
            for p in &svc.patterns {
                h.update(p.as_bytes());
                h.update(b",");
            }
            for a in &svc.exact_aliases {
                h.update(a.as_bytes());
                h.update(b",");
            }
            h.update(svc.min_usd.to_bits().to_le_bytes());
            h.update(svc.est_usd.to_bits().to_le_bytes());
            h.update(svc.max_usd.to_bits().to_le_bytes());
            h.update(svc.assumption.as_bytes());
        }
    }
    format!("sha256:{}", hex::encode(h.finalize()))
}

pub(super) fn lookup_sku_unit_price_usd(sku: &str) -> Option<(f64, f64, f64, &'static str)> {
    let needle = sku.trim().to_ascii_lowercase();
    let t = table()?;
    t.skus
        .iter()
        .find(|entry| entry.aliases.iter().any(|a| a == &needle))
        .map(|entry| {
            (
                entry.min_usd,
                entry.est_usd,
                entry.max_usd,
                entry.assumption.as_str(),
            )
        })
}

pub(super) fn baseline_service_entry(slug: &str) -> Option<&'static PricingServiceEntry> {
    let leaf = slug.trim().rsplit(':').next().unwrap_or(slug);
    let s = leaf.to_ascii_lowercase();
    let t = table()?;
    t.services.iter().find(|svc| {
        svc.patterns.iter().any(|p| s.contains(p.as_str()))
            || svc.exact_aliases.iter().any(|a| a == &s)
    })
}

#[cfg(test)]
pub(super) fn baseline_unit_price_usd(slug: &str) -> Option<(f64, f64, f64, &'static str)> {
    baseline_service_entry(slug).map(|svc| {
        (
            svc.min_usd,
            svc.est_usd,
            svc.max_usd,
            svc.assumption.as_str(),
        )
    })
}

pub(super) fn lookup_aws_service_code(slug: &str) -> Option<&'static str> {
    aws_service_code_for_slug(slug)
}

/// Resolves a catalog service slug to its AWS Price List ServiceCode.
pub fn aws_service_code_for_slug(slug: &str) -> Option<&'static str> {
    let trimmed = slug.trim();
    let leaf = trimmed
        .rsplit(':')
        .next()
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    let t = table()?;
    if let Some(code) = t.code_only_aliases.get(&leaf) {
        return Some(code.as_str());
    }
    t.services
        .iter()
        .find(|svc| svc.id == leaf || svc.exact_aliases.iter().any(|a| a == &leaf))
        .or_else(|| {
            t.services
                .iter()
                .find(|svc| svc.patterns.iter().any(|p| leaf.contains(p.as_str())))
        })
        .map(|svc| svc.aws_service_code.as_str())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pricing_ssot_table_has_100_percent_baseline_sku_and_service_code_parity(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let t = table().ok_or("embedded pricing table failed to parse")?;
        assert!(!t.services.is_empty());
        assert!(!t.skus.is_empty());

        for svc in &t.services {
            assert!(
                !svc.aws_service_code.trim().is_empty(),
                "service '{}' missing aws_service_code",
                svc.id
            );
            assert!(
                svc.min_usd.is_finite()
                    && svc.est_usd.is_finite()
                    && svc.max_usd.is_finite()
                    && 0.0 <= svc.min_usd
                    && svc.min_usd <= svc.est_usd
                    && svc.est_usd <= svc.max_usd,
                "invalid price bounds for '{}'",
                svc.id
            );
            assert!(
                lookup_sku_unit_price_usd(&svc.default_sku).is_some(),
                "service '{}' default_sku '{}' missing from skus table",
                svc.id,
                svc.default_sku
            );
            assert!(
                baseline_unit_price_usd(&svc.id).is_some(),
                "service '{}' id does not resolve baseline_unit_price_usd",
                svc.id
            );
            assert_eq!(
                lookup_aws_service_code(&svc.id),
                Some(svc.aws_service_code.as_str()),
                "service '{}' id does not map back to aws_service_code",
                svc.id
            );
            for alias in &svc.exact_aliases {
                assert!(
                    baseline_unit_price_usd(alias).is_some(),
                    "alias '{alias}' of '{}' missing baseline price",
                    svc.id
                );
                assert!(
                    lookup_aws_service_code(alias).is_some(),
                    "alias '{alias}' of '{}' missing aws_service_code",
                    svc.id
                );
            }
        }

        for sku in &t.skus {
            assert!(
                sku.min_usd.is_finite()
                    && sku.est_usd.is_finite()
                    && sku.max_usd.is_finite()
                    && 0.0 <= sku.min_usd
                    && sku.min_usd <= sku.est_usd
                    && sku.est_usd <= sku.max_usd,
                "invalid price bounds on sku {:?}",
                sku.aliases
            );
        }

        for drifting in [
            "backup",
            "dms",
            "transfer-family",
            "ses",
            "iot-core",
            "guardduty",
            "timestream",
            "datasync",
            "cloudtrail",
            "documentdb",
        ] {
            let entry = t
                .services
                .iter()
                .find(|s| s.id == drifting)
                .ok_or_else(|| format!("missing drifting service '{drifting}'"))?;
            assert!(baseline_unit_price_usd(drifting).is_some());
            assert!(lookup_sku_unit_price_usd(&entry.default_sku).is_some());
            assert!(lookup_aws_service_code(drifting).is_some());
        }

        assert_eq!(region_multiplier_for("us-east-1"), 1.0);
        assert_eq!(region_multiplier_for("ap-southeast-1"), 1.12);
        assert_eq!(region_multiplier_for("unknown-region"), 1.05);
        Ok(())
    }

    #[test]
    fn free_services_and_v2_catalog_metadata_are_present() -> Result<(), Box<dyn std::error::Error>>
    {
        for slug in [
            "aws-identity-and-access-management",
            "aws-systems-manager",
            "amazon-virtual-private-cloud",
            "internet-gateway",
            "vpc-gateway-endpoint",
            "security-group",
            "aws-certificate-manager",
            "aws-cloudformation",
            "aws-organizations",
        ] {
            let entry = baseline_service_entry(slug)
                .ok_or_else(|| format!("missing free service entry for {slug}"))?;
            assert_eq!(entry.billing_model, BillingModel::Free, "{slug}");
            assert_eq!(entry.est_usd, 0.0, "{slug}");
        }
        let meta = catalog_metadata(None);
        assert_eq!(meta.publication_date, "2026-12-01");
        assert!(!meta.sku_hints.is_empty());
        Ok(())
    }
}
