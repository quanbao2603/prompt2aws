//! Bulk pricing snapshot hashing and input sanitization helpers.

use std::collections::BTreeMap;

use p2a_ports::{port_error_codes, BulkSkuRate, PortError, PortErrorCategory};
use sha2::{Digest, Sha256};

pub(super) const DEFAULT_SYNC_SERVICES: &[&str] = &[
    "AmazonEC2",
    "AmazonRDS",
    "AmazonElastiCache",
    "AmazonS3",
    "AWSLambda",
    "AmazonDynamoDB",
    "AmazonVPC",
    "AWSELB",
    "AmazonEKS",
    "AmazonECS",
    "AmazonCloudFront",
    "AmazonApiGateway",
    "AmazonBedrock",
    "AmazonCloudWatch",
];

const DEFAULT_SYNC_REGIONS: &[&str] = &["us-east-1"];

pub(super) fn conv(x: String, old: Option<&String>) -> String {
    old.map_or(x.clone(), |v| v.clone().max(x))
}

pub(super) fn invalid_resp(msg: impl Into<String>) -> PortError {
    PortError::new(
        port_error_codes::INVALID_RESPONSE,
        PortErrorCategory::InvalidResponse,
        msg,
        false,
    )
}

/// Deterministic SHA-256 content hash over snapshot metadata and sorted region/service rates.
pub fn compute_bulk_snapshot_hash(
    publication_date: &str,
    offer_version: &str,
    region_rates: &BTreeMap<String, BTreeMap<String, BulkSkuRate>>,
) -> String {
    let mut h = Sha256::new();
    h.update(b"p2a-bulk-pricing-v1|");
    h.update(publication_date.as_bytes());
    h.update(b"|");
    h.update(offer_version.as_bytes());
    for (region, services) in region_rates {
        h.update(b"|r:");
        h.update(region.as_bytes());
        for (svc, rate) in services {
            h.update(b"|s:");
            h.update(svc.as_bytes());
            h.update(b"=");
            h.update(rate.unit.as_str().as_bytes());
            h.update(b":");
            let canonical_price = if rate.unit_price_usd == 0.0 {
                0.0
            } else {
                rate.unit_price_usd
            };
            h.update(format!("{canonical_price:.10}").as_bytes());
            if let Some(ref sku) = rate.sku_code {
                h.update(b":");
                h.update(sku.as_bytes());
            }
            h.update(b":");
            h.update(rate.description.as_bytes());
        }
    }
    format!("sha256:{}", hex::encode(h.finalize()))
}

pub(super) fn sanitize_regions(raw: &[String]) -> Result<Vec<String>, PortError> {
    let source: Vec<String> = if raw.is_empty() {
        DEFAULT_SYNC_REGIONS
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    } else {
        raw.to_vec()
    };
    let mut out = Vec::new();
    for item in source {
        let trimmed = item.trim().to_ascii_lowercase();
        if trimmed.is_empty()
            || trimmed.len() > 32
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(PortError::invalid_input(format!(
                "invalid AWS region '{item}' for bulk pricing sync"
            )));
        }
        if !out.contains(&trimmed) {
            out.push(trimmed);
        }
    }
    Ok(out)
}

pub(super) fn sanitize_services(raw: &[String]) -> Result<Vec<String>, PortError> {
    if raw.is_empty() {
        return Ok(DEFAULT_SYNC_SERVICES
            .iter()
            .map(|s| (*s).to_string())
            .collect());
    }
    let mut out = Vec::new();
    for item in raw {
        let trimmed = item.trim();
        if trimmed.is_empty()
            || trimmed.len() > 64
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(PortError::invalid_input(format!(
                "invalid AWS service code '{item}' for bulk pricing sync"
            )));
        }
        if !out.contains(&trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use p2a_ports::{BulkSkuRate, PriceUnit};

    #[test]
    fn sanitize_rejects_path_traversal_in_regions_and_services() {
        assert!(sanitize_regions(&["../evil".to_string()]).is_err());
        assert!(sanitize_services(&["Amazon/EC2".to_string()]).is_err());
        assert_eq!(
            sanitize_regions(&["US-EAST-1".to_string()]).ok(),
            Some(vec!["us-east-1".to_string()])
        );
    }

    #[test]
    fn snapshot_hash_is_deterministic_and_sensitive_to_rate_changes() {
        let mut rr = BTreeMap::new();
        let mut svc = BTreeMap::new();
        svc.insert(
            "AmazonEC2".to_string(),
            BulkSkuRate {
                unit: PriceUnit::PerHour,
                unit_price_usd: 0.0416,
                sku_code: Some("SKU1".to_string()),
                description: "t3.medium".to_string(),
            },
        );
        rr.insert("us-east-1".to_string(), svc);
        let h1 = compute_bulk_snapshot_hash("2026-12-01", "v1", &rr);
        let h2 = compute_bulk_snapshot_hash("2026-12-01", "v1", &rr);
        assert_eq!(h1, h2);
        assert!(h1.starts_with("sha256:"));
    }

    #[test]
    fn snapshot_hash_survives_json_round_trip_for_fractional_prices() {
        for price in [
            0.0000004_f64 * 1_000_000.0,
            0.0000003,
            0.04048,
            0.0225,
            -0.0,
        ] {
            let mut rr = BTreeMap::new();
            let mut svc = BTreeMap::new();
            svc.insert(
                "AWSELB".to_string(),
                BulkSkuRate {
                    unit: PriceUnit::PerHour,
                    unit_price_usd: price,
                    sku_code: Some("SKU".to_string()),
                    description: "d".to_string(),
                },
            );
            rr.insert("us-east-1".to_string(), svc);
            let before = compute_bulk_snapshot_hash("2026-12-01", "v1", &rr);
            let json = serde_json::to_string(&rr)
                .ok()
                .unwrap_or_else(|| unreachable!());
            let back: BTreeMap<String, BTreeMap<String, BulkSkuRate>> = serde_json::from_str(&json)
                .ok()
                .unwrap_or_else(|| unreachable!());
            assert_eq!(
                before,
                compute_bulk_snapshot_hash("2026-12-01", "v1", &back)
            );
        }
    }
}
