//! Offline AWS price table lookups and deterministic SHA-256 table hashing (`CORE-P1-4`).

use sha2::{Digest, Sha256};

use super::rates_baseline::BASELINE_PRICE_TABLE;
use super::rates_sku::SKU_PRICE_TABLE;
use super::{OFFLINE_PRICE_SNAPSHOT_DATE, PRICING_ENGINE_VERSION};

pub(super) fn compute_price_table_hash() -> String {
    let mut h = Sha256::new();
    h.update(PRICING_ENGINE_VERSION.as_bytes());
    h.update(b"|");
    h.update(OFFLINE_PRICE_SNAPSHOT_DATE.as_bytes());
    for (aliases, min, est, max, assumption) in SKU_PRICE_TABLE {
        h.update(b"|sku:");
        for a in *aliases {
            h.update(a.as_bytes());
            h.update(b",");
        }
        h.update(min.to_bits().to_le_bytes());
        h.update(est.to_bits().to_le_bytes());
        h.update(max.to_bits().to_le_bytes());
        h.update(assumption.as_bytes());
    }
    for (patterns, exact_aliases, min, est, max, assumption) in BASELINE_PRICE_TABLE {
        h.update(b"|base:");
        for p in *patterns {
            h.update(p.as_bytes());
            h.update(b",");
        }
        for a in *exact_aliases {
            h.update(a.as_bytes());
            h.update(b",");
        }
        h.update(min.to_bits().to_le_bytes());
        h.update(est.to_bits().to_le_bytes());
        h.update(max.to_bits().to_le_bytes());
        h.update(assumption.as_bytes());
    }
    format!("sha256:{}", hex::encode(h.finalize()))
}

pub(super) fn lookup_sku_unit_price_usd(sku: &str) -> Option<(f64, f64, f64, &'static str)> {
    let needle = sku.trim().to_ascii_lowercase();
    SKU_PRICE_TABLE
        .iter()
        .find(|(aliases, ..)| aliases.contains(&needle.as_str()))
        .map(|(_, min, est, max, assumption)| (*min, *est, *max, *assumption))
}

pub(super) fn baseline_unit_price_usd(slug: &str) -> Option<(f64, f64, f64, &'static str)> {
    let s = slug.to_ascii_lowercase();
    BASELINE_PRICE_TABLE
        .iter()
        .find(|(patterns, exact, ..)| {
            patterns.iter().any(|p| s.contains(p)) || exact.iter().any(|a| s == *a)
        })
        .map(|(_, _, min, est, max, assumption)| (*min, *est, *max, *assumption))
}
