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

static PRICING_TABLE: OnceLock<Option<PricingTable>> = OnceLock::new();

pub(super) fn table() -> Option<&'static PricingTable> {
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
    t.services
        .iter()
        .find(|svc| svc.id == s || svc.exact_aliases.iter().any(|a| a == &s))
        .or_else(|| {
            t.services
                .iter()
                .find(|svc| svc.patterns.iter().any(|p| s.contains(p.as_str())))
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
