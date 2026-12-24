//! SSRF-guarded `PricingBulkSyncPort` adapter syncing official AWS Public Bulk Price List JSON.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use p2a_ports::{
    port_error_codes, BulkPricingSnapshotData, BulkPricingSyncRequest, BulkPricingSyncResult,
    BulkSkuRate, CancellationCheck, PortError, PortErrorCategory, PricingBulkSyncPort,
};
use p2a_security::OutboundNetPolicy;
use serde_json::Value;

use super::acquisition::{fetch_csv_rate, is_fallback_error, request_json_fallback};
use super::parser::{parse_offer_index_publication_date, parse_offer_rates};
use super::snapshot_hash::{
    compute_bulk_snapshot_hash, conv, invalid_resp, sanitize_regions, sanitize_services,
};
use crate::shared::ureq_transport::fetch_https_bounded_with_policy;

/// Canonical official root AWS Offer Index URL.
pub const AWS_PRICING_INDEX_URL: &str =
    "https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/index.json";
pub const AWS_PRICING_CSV_INDEX_URL: &str =
    "https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/index.csv";
/// Generated snapshot JSON filename under `~/.prompt2aws/pricing/`.
pub const AWS_PRICING_SNAPSHOT_FILENAME: &str = "aws-pricing.generated.json";
/// Byte cap for the root Offer Index JSON (`4 MiB`).
pub const MAX_BULK_INDEX_BYTES: u64 = 4 * 1024 * 1024;
/// Byte cap per service/region bulk offer JSON (`32 MiB`).
pub const MAX_BULK_OFFER_BYTES: u64 = 32 * 1024 * 1024;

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

struct SyncOutcomeAcc {
    latest_pub_date: Option<String>,
    latest_version: Option<String>,
    warnings: Vec<String>,
    failed_services: Vec<String>,
    source_urls: Vec<String>,
}

impl PricingBulkSyncPort for OfficialAwsBulkPricingSyncAdapter {
    fn load_cached_snapshot(&self) -> Result<Option<BulkPricingSnapshotData>, PortError> {
        let path = self.resolve_snapshot_path()?;
        super::snapshot_store::load_verified(&path)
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

            let verified_cache = self.load_cached_snapshot().ok().flatten();
            let mut region_rates: BTreeMap<String, BTreeMap<String, BulkSkuRate>> = verified_cache
                .as_ref()
                .map(|snap| snap.region_rates.clone())
                .unwrap_or_default();
            let mut out = SyncOutcomeAcc {
                latest_pub_date: index_pub_date,
                latest_version: None,
                warnings: Vec::new(),
                failed_services: Vec::new(),
                source_urls: vec![index_url],
            };

            for region in &regions {
                sync_region(
                    RegionSyncCtx {
                        policy: &policy,
                        base: &base,
                        region,
                        services: &services,
                        verified_cache: verified_cache.as_ref(),
                        region_rates: &mut region_rates,
                        out: &mut out,
                    },
                    cancel,
                )
                .await?;
            }
            finalize_sync_result(&snapshot_path, regions, services, region_rates, out)
        })
    }
}

struct RegionSyncCtx<'a> {
    policy: &'a OutboundNetPolicy,
    base: &'a str,
    region: &'a str,
    services: &'a [String],
    verified_cache: Option<&'a BulkPricingSnapshotData>,
    region_rates: &'a mut BTreeMap<String, BTreeMap<String, BulkSkuRate>>,
    out: &'a mut SyncOutcomeAcc,
}

async fn sync_region(
    ctx: RegionSyncCtx<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<(), PortError> {
    let RegionSyncCtx {
        policy,
        base,
        region,
        services,
        verified_cache,
        region_rates,
        out,
    } = ctx;
    let mut per_service = region_rates.get(region).cloned().unwrap_or_default();
    for service in services {
        per_service.remove(service);
    }
    for service in services {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let succeeded =
            fetch_service_into(policy, base, region, service, &mut per_service, out, cancel)
                .await?;
        if !succeeded {
            out.failed_services.push(format!("{service}/{region}"));
        }
    }
    let mut retained_cached = false;
    if let Some(cached_services) = verified_cache.and_then(|snap| snap.region_rates.get(region)) {
        for service in services {
            if out
                .failed_services
                .iter()
                .any(|key| key == &format!("{service}/{region}"))
            {
                if let Some(rate) = cached_services.get(service) {
                    per_service.insert(service.clone(), rate.clone());
                    retained_cached = true;
                }
            }
        }
    }
    if retained_cached {
        out.warnings.push(format!(
            "{region}: retained verified cached rates for unavailable services"
        ));
    }
    region_rates.insert(region.to_string(), per_service);
    Ok(())
}

async fn fetch_service_into(
    policy: &OutboundNetPolicy,
    base: &str,
    region: &str,
    service: &str,
    per_service: &mut BTreeMap<String, BulkSkuRate>,
    out: &mut SyncOutcomeAcc,
    cancel: &dyn CancellationCheck,
) -> Result<bool, PortError> {
    let result = fetch_csv_rate(policy, base, service, region, cancel);
    if let Some(date) = result.publication_date.clone() {
        out.latest_pub_date = Some(conv(date, out.latest_pub_date.as_ref()));
    }
    if let Some(version) = result.offer_version.clone() {
        out.latest_version = Some(conv(version, out.latest_version.as_ref()));
    }
    let mut service_success = false;
    if let Some(rate) = result.rate {
        per_service.insert(service.to_string(), rate);
        if let Some(url) = result.source {
            out.source_urls.push(url);
        }
        return Ok(true);
    } else if result.error.as_ref().is_some_and(is_fallback_error) {
        let mut csv_or_json = result.error.clone();
        for url in [
            format!("{base}/offers/v1.0/aws/{service}/current/{region}/index.json"),
            format!("{base}/offers/v1.0/aws/{service}/current/index.json"),
        ] {
            match request_json_fallback(policy, &url, MAX_BULK_OFFER_BYTES, cancel) {
                Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                    Ok(val) => {
                        let extract = parse_offer_rates(&val);
                        if let Some(d) = extract.publication_date {
                            out.latest_pub_date = Some(conv(d, out.latest_pub_date.as_ref()));
                        }
                        if let Some(v) = extract.offer_version {
                            out.latest_version = Some(conv(v, out.latest_version.as_ref()));
                        }
                        if let Some(rate) = extract.rate {
                            per_service.insert(service.to_string(), rate);
                            service_success = true;
                            out.source_urls.push(url);
                            break;
                        }
                    }
                    Err(e) => out
                        .warnings
                        .push(format!("{service}/{region}: JSON fallback invalid: {e}")),
                },
                Err(e) if e.code == port_error_codes::CANCELLED => return Err(e),
                Err(e) if e.status_code == Some(404) => {
                    csv_or_json = Some(e);
                    continue;
                }
                Err(e) => {
                    out.warnings
                        .push(format!("{service}/{region}: JSON fallback failed: {e}"));
                    csv_or_json = Some(e);
                    break;
                }
            }
        }
        if !service_success {
            if let Some(error) = csv_or_json {
                out.warnings.push(format!("{service}/{region}: {error}"));
            }
        }
    } else if let Some(error) = result.error {
        if error.code == port_error_codes::CANCELLED {
            return Err(error);
        }
        if error.category == PortErrorCategory::Network && error.status_code.is_some() {
            out.warnings
                .push(format!("{service}/{region}: CSV unavailable: {error}"));
        } else {
            return Err(error);
        }
    }
    Ok(service_success)
}

fn finalize_sync_result(
    snapshot_path: &std::path::Path,
    regions: Vec<String>,
    services: Vec<String>,
    region_rates: BTreeMap<String, BTreeMap<String, BulkSkuRate>>,
    mut out: SyncOutcomeAcc,
) -> Result<BulkPricingSyncResult, PortError> {
    if out.failed_services.len() == services.len() * regions.len()
        && !region_rates.values().any(|rates| !rates.is_empty())
    {
        return Err(PortError::new(
            port_error_codes::NETWORK_ERROR,
            PortErrorCategory::Network,
            format!(
                "all AWS bulk pricing service/region fetches failed: {}",
                out.warnings.join("; ")
            ),
            true,
        ));
    }
    out.warnings.sort();
    out.warnings.dedup();
    out.failed_services.sort();
    out.failed_services.dedup();
    let publication_date = out.latest_pub_date.unwrap_or_else(|| "unknown".to_string());
    let offer_version = out.latest_version.unwrap_or_else(|| "current".to_string());
    let content_hash = compute_bulk_snapshot_hash(&publication_date, &offer_version, &region_rates);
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
        source_urls: out.source_urls.clone(),
        region_rates,
    };

    let unchanged = super::snapshot_store::write_atomic(snapshot_path, &snapshot)?;
    Ok(BulkPricingSyncResult {
        publication_date,
        offer_version,
        regions,
        service_count,
        sku_count,
        content_hash,
        snapshot_path_redacted: format!("~/.prompt2aws/pricing/{AWS_PRICING_SNAPSHOT_FILENAME}"),
        source_urls: out.source_urls,
        unchanged,
        warnings: out.warnings,
        failed_services: out.failed_services,
    })
}
