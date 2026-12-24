//! Wave P1 & P2 deterministic contract tests for offline metadata/preset pricing,
//! free AWS services, Multi-AZ doubling, bulk snapshots, and online SQLite quote cache.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_application::{
    aws_service_codes_for_document, catalog_metadata, estimate_offline_for_page,
    estimate_offline_for_page_with_snapshot, estimate_online_cost_with_context,
    ArchitectureGovernanceService, FindingAutoFixRequest, OnlineQuoteContext, PriceBasis,
    PricingEstimateOptions, PricingWhatIfNodeOverride, ReviewDocumentRequest, WorkloadPreset,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    BoxFuture, BulkPricingSnapshotData, BulkSkuRate, CancellationCheck, CloudPricingPort,
    CloudTargetKind, FixedClock, NeverCancelled, PortError, PriceQuote, PriceQuoteRequest,
    PriceUnit, PricingQuoteCachePort,
};
use p2a_schema::parse_yaml;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn block_on_ready<F: std::future::Future>(fut: F) -> Result<F::Output, Box<dyn std::error::Error>> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = std::pin::pin!(fut);
    match pinned.as_mut().poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("unexpected Pending in synchronous test future".into()),
    }
}

#[test]
fn wave_p1_free_services_cost_zero_and_not_unpriced() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "free_svc_doc", title: "Free Services" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "iam_1"
          kind: "service"
          label: "IAM Role"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:security:aws-identity-and-access-management", kind: "service", slug: "aws-identity-and-access-management", asset: "iam.svg" }
        - id: "vpc_1"
          kind: "service"
          label: "VPC"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:network:amazon-virtual-private-cloud", kind: "service", slug: "amazon-virtual-private-cloud", asset: "vpc.svg" }
        - id: "cfn_1"
          kind: "service"
          label: "CloudFormation"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:mgmt:aws-cloudformation", kind: "service", slug: "aws-cloudformation", asset: "cfn.svg" }
"#,
    )?;

    let report = estimate_offline_for_page(&doc, &PricingEstimateOptions::default())?;
    assert_eq!(report.total_monthly_usd_est, 0.0);
    assert!(
        report.unpriced_node_ids.is_empty(),
        "free services must not be reported unpaid: {:?}",
        report.unpriced_node_ids
    );
    assert!(
        report.unknown_sku_node_ids.is_empty(),
        "free services must not have unknown SKU: {:?}",
        report.unknown_sku_node_ids
    );
    assert_eq!(report.line_items.len(), 3);
    for line in &report.line_items {
        assert_eq!(line.price_basis, PriceBasis::FreeTierZero);
        assert_eq!(line.monthly_usd_est, 0.0);
        assert!(line.formula_breakdown.contains("Free"));
    }
    Ok(())
}

#[test]
fn wave_p1_multi_az_doubles_rds_cost_and_formula() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "rds_multiaz_p1", title: "RDS Multi-AZ" }
pages:
  - id: "p1"
    name: "Data"
    topology:
      nodes:
        - id: "rds_single"
          kind: "service"
          label: "RDS Single"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: "service", slug: "amazon-rds", asset: "rds.svg" }
          pricing: { sku: "db.t4g.medium" }
          metadata: { multi_az: false }
        - id: "rds_multi"
          kind: "service"
          label: "RDS Multi"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: "service", slug: "amazon-rds", asset: "rds.svg" }
          pricing: { sku: "db.t3.80" }
          metadata: { multi_az: true }
"#,
    )?;
    // Use identical SKU for both by replacing invalid sku in second node using What-If override below.
    let mut overrides = BTreeMap::new();
    overrides.insert(
        "rds_single".to_string(),
        PricingWhatIfNodeOverride {
            sku: Some("db.t4g.medium".to_string()),
            quantity: None,
        },
    );
    overrides.insert(
        "rds_multi".to_string(),
        PricingWhatIfNodeOverride {
            sku: Some("db.t4g.medium".to_string()),
            quantity: None,
        },
    );
    let report = estimate_offline_for_page(
        &doc,
        &PricingEstimateOptions {
            what_if_overrides: overrides,
            ..Default::default()
        },
    )?;
    let single = report
        .line_items
        .iter()
        .find(|l| l.node_id == "rds_single")
        .ok_or("missing rds_single")?;
    let multi = report
        .line_items
        .iter()
        .find(|l| l.node_id == "rds_multi")
        .ok_or("missing rds_multi")?;
    assert!(single.monthly_usd_est > 0.0, "single should be priced > 0");
    assert!(
        (multi.monthly_usd_est - single.monthly_usd_est * 2.0).abs() < 0.05,
        "Multi-AZ RDS must be 2x Single-AZ: single={}, multi={}",
        single.monthly_usd_est,
        multi.monthly_usd_est
    );
    assert!(multi.formula_breakdown.contains("Multi-AZ"));
    Ok(())
}

#[test]
fn wave_p1_workload_presets_order_dev_lt_staging_lt_prod() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "preset_doc", title: "Preset Order" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "ec2_1"
          kind: "service"
          label: "App"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:amazon-ec2", kind: "service", slug: "amazon-ec2", asset: "ec2.svg" }
          pricing: { sku: "t3.medium", quantity: 1 }
"#,
    )?;
    let dev = estimate_offline_for_page(
        &doc,
        &PricingEstimateOptions {
            workload_preset: WorkloadPreset::DevMvp,
            ..Default::default()
        },
    )?;
    let stg = estimate_offline_for_page(
        &doc,
        &PricingEstimateOptions {
            workload_preset: WorkloadPreset::Staging,
            ..Default::default()
        },
    )?;
    let prod = estimate_offline_for_page(
        &doc,
        &PricingEstimateOptions {
            workload_preset: WorkloadPreset::Production,
            ..Default::default()
        },
    )?;
    assert!(dev.total_monthly_usd_est > 0.0);
    assert!(
        dev.total_monthly_usd_est < stg.total_monthly_usd_est,
        "dev ({}) must be < staging ({})",
        dev.total_monthly_usd_est,
        stg.total_monthly_usd_est
    );
    assert!(
        stg.total_monthly_usd_est < prod.total_monthly_usd_est,
        "staging ({}) must be < production ({})",
        stg.total_monthly_usd_est,
        prod.total_monthly_usd_est
    );
    Ok(())
}

#[test]
fn wave_p1_metadata_formulas_storage_requests_tokens_and_data_transfer() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "meta_formula_doc", title: "Metadata Formulas" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "s3_data"
          kind: "service"
          label: "S3 Lake"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "s3", kind: "service", slug: "amazon-simple-storage-service", asset: "s3.svg" }
          metadata: { storage_gb: 100 }
        - id: "lambda_api"
          kind: "service"
          label: "Lambda"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "lambda", kind: "service", slug: "aws-lambda", asset: "lambda.svg" }
          metadata: { requests_per_month: 5000000, memory_mb: 512, avg_duration_ms: 200 }
        - id: "bedrock_llm"
          kind: "service"
          label: "Bedrock"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "bedrock", kind: "service", slug: "amazon-bedrock", asset: "br.svg" }
          metadata: { monthly_input_tokens_1k: 1000, monthly_output_tokens_1k: 500 }
        - id: "cf_edge"
          kind: "service"
          label: "CloudFront"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "cf", kind: "service", slug: "amazon-cloudfront", asset: "cf.svg" }
          metadata: { data_transfer_gb: 250 }
"#,
    )?;
    let report = estimate_offline_for_page(&doc, &PricingEstimateOptions::default())?;
    let find = |id: &str| {
        report
            .line_items
            .iter()
            .find(|l| l.node_id == id)
            .ok_or_else(|| format!("missing {id}"))
    };
    let s3 = find("s3_data")?;
    assert!(
        (s3.monthly_usd_est - 2.30).abs() < 0.02,
        "s3={}",
        s3.monthly_usd_est
    );
    assert_eq!(s3.billing_unit, "GB-Mo");

    let lambda = find("lambda_api")?;
    // 5M * $0.20/1M = $1.00 + compute 5M * 0.5GB * 0.2s * 0.0000166667 = $8.33 -> ~$9.33
    assert!(
        lambda.monthly_usd_est > 9.0 && lambda.monthly_usd_est < 10.0,
        "lambda={}",
        lambda.monthly_usd_est
    );
    assert_eq!(lambda.billing_unit, "1M Requests");

    let br = find("bedrock_llm")?;
    // 1000 * 0.003 + 500 * 0.015 = 3.0 + 7.5 = 10.50
    assert!(
        (br.monthly_usd_est - 10.50).abs() < 0.03,
        "bedrock={}",
        br.monthly_usd_est
    );
    assert_eq!(br.billing_unit, "1K Tokens");

    let cf = find("cf_edge")?;
    // 250 * 0.085 = 21.25
    assert!(
        (cf.monthly_usd_est - 21.25).abs() < 0.05,
        "cf={}",
        cf.monthly_usd_est
    );
    assert_eq!(cf.billing_unit, "GB");

    Ok(())
}

#[test]
fn aws_service_codes_for_document_are_sorted_deduplicated_and_ignore_unknowns() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "service_codes", title: "Service Codes" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "rds"
          kind: "service"
          label: "RDS"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "rds", kind: "service", slug: "amazon-rds" }
        - id: "ec2"
          kind: "service"
          label: "EC2"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ec2", kind: "service", slug: "amazon-ec2" }
        - id: "ec2-copy"
          kind: "service"
          label: "EC2 copy"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ec2-copy", kind: "service", slug: "amazon-ec2" }
        - id: "unknown"
          kind: "service"
          label: "Unknown"
          catalog_ref: { catalog_id: "custom", entry_id: "unknown", kind: "service", slug: "custom-unknown" }
"#,
    )?;

    assert_eq!(
        aws_service_codes_for_document(&doc),
        vec!["AmazonEC2".to_string(), "AmazonRDS".to_string()]
    );
    Ok(())
}

#[test]
fn wave_p1_bulk_snapshot_pricing_and_catalog_metadata() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "bulk_snap_doc", title: "Bulk Snapshot" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "ec2_1"
          kind: "service"
          label: "App"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ec2", kind: "service", slug: "amazon-ec2", asset: "ec2.svg" }
          pricing: { quantity: 1 }
"#,
    )?;
    let mut svc_map = BTreeMap::new();
    svc_map.insert(
        "AmazonEC2".to_string(),
        BulkSkuRate {
            unit: PriceUnit::PerHour,
            unit_price_usd: 0.05,
            sku_code: Some("SKU_BULK_EC2".to_string()),
            description: "t3.32".to_string(),
        },
    );
    let mut region_rates = BTreeMap::new();
    region_rates.insert("us-east-1".to_string(), svc_map);
    let snap = BulkPricingSnapshotData {
        schema_version: 1,
        publication_date: "2026-12-15T00:00:00Z".to_string(),
        offer_version: "v2".to_string(),
        content_hash: "sha256:testbulk".to_string(),
        source_urls: vec![
            "https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/index.json".to_string(),
        ],
        region_rates,
    };
    let report = estimate_offline_for_page_with_snapshot(
        &doc,
        &PricingEstimateOptions::default(),
        Some(&snap),
    )?;
    assert_eq!(report.effective_date, "2026-12-15T00:00:00Z");
    let line = report.line_items.first().ok_or("missing line")?;
    assert_eq!(line.price_basis, PriceBasis::AwsBulkSnapshot);
    assert!(
        (line.monthly_usd_est - 36.50).abs() < 0.1,
        "est={}",
        line.monthly_usd_est
    );

    let meta = catalog_metadata(None);
    assert!(meta
        .snapshot_source
        .starts_with("embedded_official_snapshot:"));
    assert!(
        meta.sku_hints
            .values()
            .any(|list| list.iter().any(|s| s == "t3.medium")),
        "catalog metadata must provide dynamic SKU hints for t3.medium"
    );
    Ok(())
}

struct RecordingOnlinePort {
    calls: Arc<AtomicUsize>,
}

impl CloudPricingPort for RecordingOnlinePort {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::AwsLive
    }
    fn can_price(&self) -> bool {
        true
    }
    fn quote_service<'a>(
        &'a self,
        request: PriceQuoteRequest,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Option<PriceQuote>, PortError>> {
        Box::pin(async move {
            let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            if request.service_code == "AmazonEC2" {
                let price = 0.04 + (n as f64) * 0.01;
                return Ok(Some(PriceQuote {
                    service_code: request.service_code,
                    region: request.region,
                    hourly_usd: price,
                    monthly_usd_est: (price * 730.0 * 100.0).round() / 100.0,
                    source: "aws-pricing-api-live".to_string(),
                    effective_date: "2026-12-15".to_string(),
                    unit: PriceUnit::PerHour,
                    unit_price_usd: price,
                    sku_code: Some(format!("SKU_CALL_{n}")),
                    aws_description: "Linux t3.medium".to_string(),
                }));
            }
            Ok(None)
        })
    }
}

type CacheKey = (String, String, String);

#[derive(Default)]
struct MemoryQuoteCache {
    rows: Mutex<BTreeMap<CacheKey, (PriceQuote, u64)>>,
}

impl PricingQuoteCachePort for MemoryQuoteCache {
    fn get_cached_quote(
        &self,
        service_code: &str,
        region: &str,
        filter_hash: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<PriceQuote>, PortError> {
        let guard = self.rows.lock().map_err(|_| {
            PortError::new(
                "TEST_LOCK",
                p2a_ports::PortErrorCategory::Internal,
                "lock poisoned",
                false,
            )
        })?;
        let key = (
            service_code.to_string(),
            region.to_string(),
            filter_hash.to_string(),
        );
        Ok(guard
            .get(&key)
            .filter(|(_, exp)| *exp > now_epoch_secs)
            .map(|(q, _)| q.clone()))
    }

    fn put_cached_quote(
        &self,
        service_code: &str,
        region: &str,
        filter_hash: &str,
        quote: &PriceQuote,
        fetched_at_epoch_secs: u64,
        ttl_secs: u64,
    ) -> Result<(), PortError> {
        let mut guard = self.rows.lock().map_err(|_| {
            PortError::new(
                "TEST_LOCK",
                p2a_ports::PortErrorCategory::Internal,
                "lock poisoned",
                false,
            )
        })?;
        guard.insert(
            (
                service_code.to_string(),
                region.to_string(),
                filter_hash.to_string(),
            ),
            (
                quote.clone(),
                fetched_at_epoch_secs.saturating_add(ttl_secs),
            ),
        );
        Ok(())
    }
}

#[test]
fn wave_p2_online_page_whatif_cache_ttl_force_refresh_and_container_rollup() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "online_p2_doc", title: "Online P2" }
pages:
  - id: "p1"
    name: "Prod Page"
    topology:
      containers:
        - { id: "vpc_1", kind: "vpc", label: "VPC" }
      nodes:
        - id: "ec2_1"
          label: "App EC2"
          parent: "vpc_1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ec2", kind: "service", slug: "amazon-ec2", asset: "ec2.svg" }
          pricing: { sku: "t3.medium", quantity: 1 }
        - id: "ec2_2"
          label: "Worker EC2"
          parent: "vpc_1"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ec2", kind: "service", slug: "amazon-ec2", asset: "ec2.svg" }
          pricing: { sku: "t3.medium", quantity: 1 }
  - id: "p2"
    name: "Secondary Page"
    topology:
      nodes:
        - id: "ec2_other"
          label: "Other EC2"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "ec2", kind: "service", slug: "amazon-ec2", asset: "ec2.svg" }
          pricing: { sku: "t3.medium", quantity: 1 }
"#,
    )?;
    let calls = Arc::new(AtomicUsize::new(0));
    let port = RecordingOnlinePort {
        calls: Arc::clone(&calls),
    };
    let cache = MemoryQuoteCache::default();
    let clock = FixedClock::at_epoch_secs(1_700_000_000);
    let mut overrides = BTreeMap::new();
    overrides.insert(
        "ec2_1".to_string(),
        PricingWhatIfNodeOverride {
            sku: Some("t3.large".to_string()),
            quantity: Some(2.0),
        },
    );
    let opts = PricingEstimateOptions {
        region: Some("us-east-1".to_string()),
        page_id: Some("p1".to_string()),
        what_if_overrides: overrides,
        workload_preset: WorkloadPreset::Production,
        force_refresh: false,
    };

    // 1. Cache miss -> 2 distinct SKU filter keys (t3.large what-if on ec2_1, t3.medium on ec2_2);
    // page_id filters out p2; totals_by_container populated.
    let ctx = OnlineQuoteContext {
        cache: Some(&cache),
        clock: Some(&clock),
        bulk_snapshot: None,
    };
    let out1 = block_on_ready(estimate_online_cost_with_context(
        &doc,
        &opts,
        &port,
        &ctx,
        &NeverCancelled,
    ))??;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(out1.live_quoted_nodes.len(), 2);
    assert!(!out1
        .report
        .line_items
        .iter()
        .any(|l| l.node_id == "ec2_other"));
    let vpc_total = out1
        .report
        .totals_by_container
        .get("vpc_1")
        .copied()
        .unwrap_or(0.0);
    assert_eq!(vpc_total, out1.report.total_monthly_usd_est);
    // 2 calls: first returns 0.05/hr, second 0.06/hr; ec2_1 qty=2 => 73.00, ec2_2 qty=1 => 43.80
    assert!((out1.report.total_monthly_usd_est - 116.80).abs() < 0.05);
    assert!(out1
        .report
        .line_items
        .iter()
        .all(|l| l.price_basis == PriceBasis::AwsLiveApi));

    // 2. Cache hit -> zero additional live calls.
    let out2 = block_on_ready(estimate_online_cost_with_context(
        &doc,
        &opts,
        &port,
        &ctx,
        &NeverCancelled,
    ))??;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        out2.report.total_monthly_usd_est,
        out1.report.total_monthly_usd_est
    );

    // 3. Force refresh -> bypasses cache and hits live port again (2 more calls).
    let opts_force = PricingEstimateOptions {
        force_refresh: true,
        ..opts.clone()
    };
    let out3 = block_on_ready(estimate_online_cost_with_context(
        &doc,
        &opts_force,
        &port,
        &ctx,
        &NeverCancelled,
    ))??;
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert!(out3.report.total_monthly_usd_est != out1.report.total_monthly_usd_est);

    // 4. Expire TTL (24h + 1s) -> cache miss triggers 2 more live calls.
    clock.advance_secs(86_401);
    let out4 = block_on_ready(estimate_online_cost_with_context(
        &doc,
        &opts,
        &port,
        &ctx,
        &NeverCancelled,
    ))??;
    assert_eq!(calls.load(Ordering::SeqCst), 6);
    assert!(out4.report.total_monthly_usd_est != out3.report.total_monthly_usd_est);
    Ok(())
}

#[test]
fn wave_p1_multiaz_autofix_preview_produces_positive_cost_delta() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "rds_autofix_p1", title: "RDS Multi-AZ Auto-Fix" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      containers:
        - { id: "vpc_1", kind: "vpc", label: "VPC" }
        - { id: "sub_priv", kind: "private_subnet", label: "Private Subnet", parent: "vpc_1" }
      nodes:
        - id: "rds_1"
          kind: "service"
          label: "Primary RDS"
          parent: "sub_priv"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:databases:amazon-rds", kind: "service", slug: "amazon-rds", asset: "rds.svg" }
          pricing: { sku: "db.t4g.medium", quantity: 1 }
          metadata: { multi_az: false }
"#,
    )?;
    let reg = CatalogRegistry::from_embedded()?;
    let gov = ArchitectureGovernanceService::new();
    let bundle = gov.review_document_with_budget_policy(ReviewDocumentRequest {
        doc: &doc,
        policy_budget_usd: Some(1_000.0),
        request_budget_usd: None,
        waivers: Vec::new(),
        now_epoch_secs: 1_700_000_000,
        strict_guardrails: false,
        include_not_applicable: false,
    })?;
    let finding = bundle
        .review
        .findings
        .iter()
        .find(|f| f.rule_id == "REL-MULTI-AZ-MISSING-001")
        .ok_or("expected REL-MULTI-AZ-MISSING-001 finding on single-AZ RDS")?;

    let preview = gov.preview_finding_autofix_with_budget_policy(FindingAutoFixRequest {
        doc: &doc,
        registry: &reg,
        finding_id: &finding.finding_id,
        policy_budget_usd: Some(1_000.0),
        request_budget_usd: None,
        now_epoch_secs: 1_700_000_000,
        cancel: &NeverCancelled,
    })?;
    let before = preview
        .guardrail_preview
        .cost_delta
        .before_estimate
        .total_monthly_usd_est;
    let after = preview
        .guardrail_preview
        .cost_delta
        .proposed_estimate
        .total_monthly_usd_est;
    assert!(before > 0.0, "before est must be priced > 0, got {before}");
    assert!(
        preview.guardrail_preview.cost_delta.delta_monthly_usd > 0.0,
        "Multi-AZ Auto-Fix cost delta must be > 0, got {}",
        preview.guardrail_preview.cost_delta.delta_monthly_usd
    );
    assert!(
        after > before,
        "after ({after}) must exceed before ({before})"
    );
    Ok(())
}
