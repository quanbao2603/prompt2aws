//! Unified embedded AWS pricing SSOT table (`S3-4`, `CORE-P1-4`).
//!
//! Parses `data/pricing_table.yaml` deterministically once via read-only `OnceLock`
//! so region multipliers, offline service baselines, SKU unit prices, and online
//! AWS Price List `ServiceCode` mappings share a single source of truth.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{OFFLINE_PRICE_SNAPSHOT_DATE, PRICING_ENGINE_VERSION};

const EMBEDDED_PRICING_TABLE_YAML: &str = include_str!("../../data/pricing_table.yaml");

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
    pub default_region_multiplier: f64,
    pub region_multipliers: BTreeMap<String, f64>,
    #[serde(default)]
    pub code_only_aliases: BTreeMap<String, String>,
    pub services: Vec<PricingServiceEntry>,
    pub skus: Vec<PricingSkuEntry>,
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
    h.update(OFFLINE_PRICE_SNAPSHOT_DATE.as_bytes());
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

pub(super) fn baseline_unit_price_usd(slug: &str) -> Option<(f64, f64, f64, &'static str)> {
    let leaf = slug.trim().rsplit(':').next().unwrap_or(slug);
    let s = leaf.to_ascii_lowercase();
    let t = table()?;
    t.services
        .iter()
        .find(|svc| {
            svc.patterns.iter().any(|p| s.contains(p.as_str()))
                || svc.exact_aliases.iter().any(|a| a == &s)
        })
        .map(|svc| {
            (
                svc.min_usd,
                svc.est_usd,
                svc.max_usd,
                svc.assumption.as_str(),
            )
        })
}

pub(super) fn lookup_aws_service_code(slug: &str) -> Option<&'static str> {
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
}
