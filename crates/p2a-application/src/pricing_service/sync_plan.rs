//! Pure planning helpers for non-blocking AWS bulk price auto-sync (`Option A`).
//!
//! Zero OS, network, or clock access: callers inject `now_unix_secs` from `ClockPort`.

use std::collections::BTreeMap;

use p2a_ports::{BulkPricingSnapshotData, BulkPricingSyncResult, BulkSkuRate};

const SECS_PER_DAY: u64 = 86_400;
const DEFAULT_REGION: &str = "us-east-1";

/// Days since 1970-01-01 for a proleptic Gregorian civil date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Parses the `YYYY-MM-DD` prefix of an AWS `publicationDate` into days since epoch.
pub(crate) fn parse_publication_day(raw: &str) -> Option<i64> {
    let head = raw.trim().get(..10)?;
    let mut parts = head.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(days_from_civil(year, month, day))
}

/// True when the snapshot publication date is within `ttl_days` of `now_unix_secs`.
/// Unparseable dates are treated as stale so the caller refreshes them.
pub(crate) fn is_snapshot_fresh(publication_date: &str, now_unix_secs: u64, ttl_days: u32) -> bool {
    let Some(pub_day) = parse_publication_day(publication_date) else {
        return false;
    };
    let now_day = (now_unix_secs / SECS_PER_DAY) as i64;
    now_day - pub_day <= i64::from(ttl_days)
}

/// Trims, lowercases, de-duplicates regions; falls back to `us-east-1` when empty.
pub(crate) fn normalize_regions(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for region in raw
        .iter()
        .map(|r| r.trim().to_ascii_lowercase())
        .filter(|r| !r.is_empty())
    {
        if !out.contains(&region) {
            out.push(region);
        }
    }
    if out.is_empty() {
        out.push(DEFAULT_REGION.to_string());
    }
    out
}

/// Returns `(regions_to_fetch, services_to_fetch)` when any requested `(region, service)` is
/// absent from the verified snapshot, or `None` when the snapshot already covers everything.
pub(crate) fn missing_bulk_rates(
    snapshot: &BulkPricingSnapshotData,
    regions: &[String],
    services: &[String],
) -> Option<(Vec<String>, Vec<String>)> {
    let mut missing_regions: Vec<String> = Vec::new();
    let mut missing_services: Vec<String> = Vec::new();
    for region in regions {
        let cached: Option<&BTreeMap<String, BulkSkuRate>> = snapshot.region_rates.get(region);
        let mut region_missing = false;
        for service in services {
            if !cached.is_some_and(|rates| rates.contains_key(service)) {
                region_missing = true;
                if !missing_services.contains(service) {
                    missing_services.push(service.clone());
                }
            }
        }
        if region_missing {
            missing_regions.push(region.clone());
        }
    }
    (!missing_regions.is_empty()).then_some((missing_regions, missing_services))
}

/// Builds a no-network `unchanged` sync summary from a verified cached snapshot (or empty).
pub(crate) fn unchanged_sync_summary(
    snapshot: Option<&BulkPricingSnapshotData>,
    regions: Vec<String>,
) -> BulkPricingSyncResult {
    let (publication_date, offer_version, content_hash, source_urls, service_count, sku_count) =
        match snapshot {
            Some(snap) => {
                let services: std::collections::BTreeSet<&String> =
                    snap.region_rates.values().flat_map(|m| m.keys()).collect();
                let skus = snap
                    .region_rates
                    .values()
                    .flat_map(|m| m.values())
                    .filter(|r| r.sku_code.is_some())
                    .count();
                (
                    snap.publication_date.clone(),
                    snap.offer_version.clone(),
                    snap.content_hash.clone(),
                    snap.source_urls.clone(),
                    services.len(),
                    skus,
                )
            }
            None => (
                String::new(),
                String::new(),
                String::new(),
                Vec::new(),
                0,
                0,
            ),
        };
    BulkPricingSyncResult {
        publication_date,
        offer_version,
        regions,
        service_count,
        sku_count,
        content_hash,
        snapshot_path_redacted: "~/.prompt2aws/pricing/aws-pricing.generated.json".to_string(),
        source_urls,
        unchanged: true,
        warnings: Vec::new(),
        failed_services: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-12-20T01:00:00Z
    const NOW: u64 = 20_807 * SECS_PER_DAY + 3_600;

    fn snapshot_with(
        region: &str,
        services: &[&str],
        publication_date: &str,
    ) -> BulkPricingSnapshotData {
        let mut per_service = BTreeMap::new();
        for svc in services {
            per_service.insert(
                (*svc).to_string(),
                BulkSkuRate {
                    unit: p2a_ports::PriceUnit::PerHour,
                    unit_price_usd: 0.0225,
                    sku_code: Some("SKU".to_string()),
                    description: "test".to_string(),
                },
            );
        }
        let mut region_rates = BTreeMap::new();
        region_rates.insert(region.to_string(), per_service);
        BulkPricingSnapshotData {
            schema_version: 1,
            publication_date: publication_date.to_string(),
            offer_version: "v1".to_string(),
            content_hash: "sha256:x".to_string(),
            source_urls: Vec::new(),
            region_rates,
        }
    }

    #[test]
    fn civil_day_conversion_matches_known_epoch_offsets() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(parse_publication_day("2026-12-20T01:00:00Z"), Some(20_807));
        assert_eq!(parse_publication_day("not-a-date"), None);
        assert_eq!(parse_publication_day("2026-13-01"), None);
    }

    #[test]
    fn freshness_respects_thirty_day_ttl() {
        assert!(is_snapshot_fresh("2026-12-01", NOW, 30));
        assert!(!is_snapshot_fresh("2026-11-01", NOW, 30));
        assert!(!is_snapshot_fresh("", NOW, 30));
    }

    #[test]
    fn fully_cached_services_need_no_sync() {
        let snap = snapshot_with("us-east-1", &["AWSELB", "AmazonCloudFront"], "2026-12-01");
        let regions = normalize_regions(&["US-EAST-1".to_string()]);
        let services = vec!["AWSELB".to_string(), "AmazonCloudFront".to_string()];
        assert_eq!(missing_bulk_rates(&snap, &regions, &services), None);
    }

    #[test]
    fn only_missing_services_are_planned_for_sync() {
        let snap = snapshot_with("us-east-1", &["AWSELB"], "2026-12-01");
        let regions = normalize_regions(&["us-east-1".to_string()]);
        let services = vec!["AWSELB".to_string(), "AmazonRDS".to_string()];
        assert_eq!(
            missing_bulk_rates(&snap, &regions, &services),
            Some((vec!["us-east-1".to_string()], vec!["AmazonRDS".to_string()]))
        );
    }

    #[test]
    fn missing_region_triggers_sync_for_that_region_only() {
        let snap = snapshot_with("us-east-1", &["AWSELB"], "2026-12-01");
        let regions = vec!["us-east-1".to_string(), "eu-west-1".to_string()];
        let services = vec!["AWSELB".to_string()];
        assert_eq!(
            missing_bulk_rates(&snap, &regions, &services),
            Some((vec!["eu-west-1".to_string()], vec!["AWSELB".to_string()]))
        );
    }

    #[test]
    fn normalize_regions_defaults_and_dedupes() {
        assert_eq!(normalize_regions(&[]), vec!["us-east-1".to_string()]);
        assert_eq!(
            normalize_regions(&[" EU-West-1 ".to_string(), "eu-west-1".to_string()]),
            vec!["eu-west-1".to_string()]
        );
    }
}
