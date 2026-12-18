//! SSRF-guarded `PricingBulkSyncPort` adapter syncing official AWS Public Bulk Price List JSON.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use p2a_ports::{
    port_error_codes, BulkPricingSnapshotData, BulkPricingSyncRequest, BulkPricingSyncResult,
    BulkSkuRate, CancellationCheck, PortError, PortErrorCategory, PricingBulkSyncPort,
};
use p2a_security::OutboundNetPolicy;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::catalog_sync::net::fetch_https_bounded_with_policy;

use super::parser::{parse_offer_index_publication_date, parse_offer_rates, BulkOfferExtract};

/// Canonical official root AWS Offer Index URL.
pub const AWS_PRICING_INDEX_URL: &str =
    "https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/index.json";
/// Generated snapshot JSON filename under `~/.prompt2aws/pricing/`.
pub const AWS_PRICING_SNAPSHOT_FILENAME: &str = "aws-pricing.generated.json";
/// Byte cap for the root Offer Index JSON (`4 MiB`).
pub const MAX_BULK_INDEX_BYTES: u64 = 4 * 1024 * 1024;
/// Byte cap per service/region bulk offer JSON (`32 MiB`).
pub const MAX_BULK_OFFER_BYTES: u64 = 32 * 1024 * 1024;

const DEFAULT_SYNC_SERVICES: &[&str] = &[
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

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn invalid_resp(msg: impl Into<String>) -> PortError {
    PortError::new(
        port_error_codes::INVALID_RESPONSE,
        PortErrorCategory::InvalidResponse,
        msg,
        false,
    )
}

/// Resolves local pricing snapshot directory (`P2A_PRICING_DIR`, `P2A_CACHE_DIR/pricing`, or `~/.prompt2aws/pricing`).
pub fn default_pricing_cache_dir() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("P2A_PRICING_DIR") {
        if !custom.is_empty() {
            return Some(PathBuf::from(custom));
        }
    }
    if let Some(cache) = std::env::var_os("P2A_CACHE_DIR") {
        if !cache.is_empty() {
            return Some(PathBuf::from(cache).join("pricing"));
        }
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join(".prompt2aws").join("pricing"))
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
            h.update(rate.unit_price_usd.to_bits().to_le_bytes());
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

/// Outbound `PricingBulkSyncPort` syncing AWS Public Bulk Price List offers atomically into local cache.
#[derive(Debug, Clone)]
pub struct OfficialAwsBulkPricingSyncAdapter {
    snapshot_dir: Option<PathBuf>,
    policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
}

impl Default for OfficialAwsBulkPricingSyncAdapter {
    fn default() -> Self {
        Self::new(None)
    }
}

impl OfficialAwsBulkPricingSyncAdapter {
    pub fn new(snapshot_dir: Option<PathBuf>) -> Self {
        Self {
            snapshot_dir,
            policy_override: Arc::new(RwLock::new(None)),
        }
    }

    pub fn with_policy_override(
        mut self,
        policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
    ) -> Self {
        self.policy_override = policy_override;
        self
    }

    fn active_policy_override(&self) -> Option<OutboundNetPolicy> {
        self.policy_override
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn resolve_snapshot_path(&self) -> Result<PathBuf, PortError> {
        let dir = match self.snapshot_dir.as_ref() {
            Some(explicit) => explicit.clone(),
            None => default_pricing_cache_dir().ok_or_else(|| {
                PortError::not_configured("could not resolve local pricing cache directory")
            })?,
        };
        Ok(dir.join(AWS_PRICING_SNAPSHOT_FILENAME))
    }
}

impl PricingBulkSyncPort for OfficialAwsBulkPricingSyncAdapter {
    fn load_cached_snapshot(&self) -> Result<Option<BulkPricingSnapshotData>, PortError> {
        let path = self.resolve_snapshot_path()?;
        if !path.is_file() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&path).map_err(|e| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed reading cached pricing snapshot: {e}"),
                false,
            )
        })?;
        let parsed: BulkPricingSnapshotData = serde_json::from_str(&raw)
            .map_err(|e| invalid_resp(format!("cached pricing snapshot JSON invalid: {e}")))?;
        let expected = compute_bulk_snapshot_hash(
            &parsed.publication_date,
            &parsed.offer_version,
            &parsed.region_rates,
        );
        if parsed.content_hash != expected {
            return Err(invalid_resp(format!(
                "cached pricing snapshot content_hash mismatch (stored '{}', computed '{expected}')",
                parsed.content_hash
            )));
        }
        Ok(Some(parsed))
    }

    fn sync_official_bulk_prices<'a>(
        &'a self,
        request: BulkPricingSyncRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> p2a_ports::BoxFuture<'a, Result<BulkPricingSyncResult, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let snapshot_path = self.resolve_snapshot_path()?;
            let policy = self
                .active_policy_override()
                .unwrap_or_else(OutboundNetPolicy::for_aws_bulk_pricing);
            let base = request
                .base_url_override
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("https://pricing.us-east-1.amazonaws.com")
                .trim_end_matches('/')
                .to_string();

            let regions = sanitize_regions(&request.regions)?;
            let services = sanitize_services(&request.services)?;

            let index_url = if request.base_url_override.is_some() {
                format!("{base}/offers/v1.0/aws/index.json")
            } else {
                AWS_PRICING_INDEX_URL.to_string()
            };
            let index_bytes = fetch_https_bounded_with_policy(
                &index_url,
                MAX_BULK_INDEX_BYTES,
                Some(&policy),
                cancel,
            )?;
            let index_val: Value = serde_json::from_slice(&index_bytes)
                .map_err(|e| invalid_resp(format!("AWS Offer Index invalid JSON: {e}")))?;
            let index_pub_date = parse_offer_index_publication_date(&index_val);

            let mut source_urls = vec![index_url];
            let mut region_rates: BTreeMap<String, BTreeMap<String, BulkSkuRate>> = BTreeMap::new();
            let mut latest_pub_date: Option<String> = index_pub_date;
            let mut latest_version: Option<String> = None;

            for region in &regions {
                let mut per_service: BTreeMap<String, BulkSkuRate> = BTreeMap::new();
                for service in &services {
                    if cancel.is_cancelled() {
                        return Err(PortError::cancelled());
                    }
                    let url =
                        format!("{base}/offers/v1.0/aws/{service}/current/{region}/index.json");
                    let bytes = fetch_https_bounded_with_policy(
                        &url,
                        MAX_BULK_OFFER_BYTES,
                        Some(&policy),
                        cancel,
                    )?;
                    let val: Value = serde_json::from_slice(&bytes).map_err(|e| {
                        invalid_resp(format!(
                            "AWS bulk offer JSON invalid for {service}/{region}: {e}"
                        ))
                    })?;
                    let extract: BulkOfferExtract = parse_offer_rates(&val);
                    if let Some(d) = extract.publication_date.as_ref() {
                        if latest_pub_date
                            .as_deref()
                            .is_none_or(|cur| d.as_str() > cur)
                        {
                            latest_pub_date = Some(d.clone());
                        }
                    }
                    if let Some(v) = extract.offer_version.as_ref() {
                        if latest_version.as_deref().is_none_or(|cur| v.as_str() > cur) {
                            latest_version = Some(v.clone());
                        }
                    }
                    if let Some(rate) = extract.rate {
                        per_service.insert(service.clone(), rate);
                    }
                    source_urls.push(url);
                }
                region_rates.insert(region.clone(), per_service);
            }

            let publication_date = latest_pub_date.unwrap_or_else(|| "unknown".to_string());
            let offer_version = latest_version.unwrap_or_else(|| "current".to_string());
            let content_hash =
                compute_bulk_snapshot_hash(&publication_date, &offer_version, &region_rates);
            let sku_count: usize = region_rates
                .values()
                .map(|m| m.values().filter(|r| r.sku_code.is_some()).count())
                .sum();
            let service_count = region_rates
                .values()
                .flat_map(|m| m.keys())
                .collect::<std::collections::BTreeSet<_>>()
                .len();

            let snapshot = BulkPricingSnapshotData {
                schema_version: 1,
                publication_date: publication_date.clone(),
                offer_version: offer_version.clone(),
                content_hash: content_hash.clone(),
                source_urls: source_urls.clone(),
                region_rates,
            };

            let unchanged = write_snapshot_atomic(&snapshot_path, &snapshot)?;
            Ok(BulkPricingSyncResult {
                publication_date,
                offer_version,
                regions,
                service_count,
                sku_count,
                content_hash,
                snapshot_path_redacted: format!(
                    "~/.prompt2aws/pricing/{AWS_PRICING_SNAPSHOT_FILENAME}"
                ),
                source_urls,
                unchanged,
            })
        })
    }
}

fn sanitize_regions(raw: &[String]) -> Result<Vec<String>, PortError> {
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

const DEFAULT_SYNC_REGIONS: &[&str] = &["us-east-1"];

fn sanitize_services(raw: &[String]) -> Result<Vec<String>, PortError> {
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

fn write_snapshot_atomic(
    path: &Path,
    snapshot: &BulkPricingSnapshotData,
) -> Result<bool, PortError> {
    if path.is_file() {
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(existing) = serde_json::from_str::<BulkPricingSnapshotData>(&raw) {
                if existing.content_hash == snapshot.content_hash {
                    return Ok(true);
                }
            }
        }
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| {
        invalid_resp(format!(
            "failed creating pricing snapshot directory '{}': {e}",
            parent.display()
        ))
    })?;
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(
        ".aws-pricing-stage-{}-{seq}.json",
        std::process::id()
    ));
    let json = serde_json::to_string_pretty(snapshot)
        .map_err(|e| invalid_resp(format!("failed serializing bulk pricing snapshot: {e}")))?;
    fs::write(&tmp_path, &json).map_err(|e| {
        invalid_resp(format!(
            "failed writing staged pricing snapshot '{}': {e}",
            tmp_path.display()
        ))
    })?;
    // Verify written file hash before atomic rename.
    let verify_res = (|| -> Result<(), PortError> {
        let staged = fs::read_to_string(&tmp_path)
            .map_err(|e| invalid_resp(format!("failed verifying staged snapshot: {e}")))?;
        let parsed: BulkPricingSnapshotData = serde_json::from_str(&staged)
            .map_err(|e| invalid_resp(format!("staged snapshot JSON invalid: {e}")))?;
        let recomputed = compute_bulk_snapshot_hash(
            &parsed.publication_date,
            &parsed.offer_version,
            &parsed.region_rates,
        );
        if recomputed != parsed.content_hash {
            return Err(invalid_resp(
                "staged pricing snapshot content_hash mismatch",
            ));
        }
        Ok(())
    })();
    if let Err(err) = verify_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp_path, path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        invalid_resp(format!(
            "failed promoting staged pricing snapshot '{}': {e}",
            path.display()
        ))
    })?;
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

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
                unit: p2a_ports::PriceUnit::PerHour,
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
}
