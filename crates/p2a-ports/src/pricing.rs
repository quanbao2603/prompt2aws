//! Segregated pricing ports & pure DTOs (online quote, bulk snapshot sync, SQLite quote cache).
//!
//! Pure hexagonal contracts with zero OS, network, clock, or runtime dependencies.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::ai::BoxFuture;
use crate::cloud::CloudTargetKind;
use crate::error::PortError;
use crate::runtime_workspace::CancellationCheck;

/// Canonical AWS pricing unit semantics. Non-hourly units MUST NEVER be multiplied by 730.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriceUnit {
    #[default]
    PerHour,
    PerGbMonth,
    PerMillionRequests,
    Per1kTokens,
    PerGb,
    PerLcuHour,
    Free,
}

impl PriceUnit {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PerHour => "Hrs",
            Self::PerGbMonth => "GB-Mo",
            Self::PerMillionRequests => "1M Requests",
            Self::Per1kTokens => "1K Tokens",
            Self::PerGb => "GB",
            Self::PerLcuHour => "LCU-Hrs",
            Self::Free => "Free",
        }
    }

    pub fn from_raw_unit(raw: &str) -> Option<Self> {
        let norm = raw.trim().to_ascii_lowercase();
        if norm.is_empty() {
            return None;
        }
        if norm == "hrs" || norm == "hour" || norm == "hours" || norm == "hr" {
            return Some(Self::PerHour);
        }
        if norm == "gb-mo" || norm == "gb-month" || norm == "gb_month" {
            return Some(Self::PerGbMonth);
        }
        if norm.contains("request") {
            return Some(Self::PerMillionRequests);
        }
        if norm.contains("1k token")
            || norm.contains("1000 token")
            || norm.contains("per token")
            || norm.contains("token")
        {
            return Some(Self::Per1kTokens);
        }
        if norm.contains("lcu") || norm.contains("acu") {
            return Some(Self::PerLcuHour);
        }
        if norm == "gb"
            || norm.starts_with("gb-")
            || norm.contains("gib")
            || norm.contains("data transfer")
        {
            return Some(Self::PerGb);
        }
        if norm == "free" {
            return Some(Self::Free);
        }
        None
    }
}

/// Request for an online unit price quote for an AWS service (`T4.2`, Wave P2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceQuoteRequest {
    pub region: String,
    pub service_code: String,
    pub instance_type_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multi_az: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database_engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_hint: Option<String>,
}

/// Online cloud price quote returned by `CloudPricingPort`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PriceQuote {
    pub service_code: String,
    pub region: String,
    pub hourly_usd: f64,
    pub monthly_usd_est: f64,
    pub source: String,
    pub effective_date: String,
    #[serde(default)]
    pub unit: PriceUnit,
    #[serde(default)]
    pub unit_price_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sku_code: Option<String>,
    #[serde(default)]
    pub aws_description: String,
}

impl PriceQuote {
    /// Convenience constructor for an hourly quote (backward-compatible with T4.2 stubs).
    pub fn hourly(
        service_code: impl Into<String>,
        region: impl Into<String>,
        hourly_usd: f64,
        source: impl Into<String>,
        effective_date: impl Into<String>,
    ) -> Self {
        Self {
            service_code: service_code.into(),
            region: region.into(),
            hourly_usd,
            monthly_usd_est: ((hourly_usd * 730.0) * 100.0).round() / 100.0,
            source: source.into(),
            effective_date: effective_date.into(),
            unit: PriceUnit::PerHour,
            unit_price_usd: hourly_usd,
            sku_code: None,
            aws_description: String::new(),
        }
    }
}

/// Optional read-only online cloud pricing port (`AGENTS.md` §4 & §8).
pub trait CloudPricingPort: Send + Sync {
    fn provider_kind(&self) -> CloudTargetKind;
    fn can_price(&self) -> bool;

    fn quote_service<'a>(
        &'a self,
        request: PriceQuoteRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Option<PriceQuote>, PortError>>;
}

/// Request-scoped target descriptor for constructing a live `CloudPricingPort` per user selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudPricingTargetRequest {
    pub region: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_override: Option<String>,
}

impl CloudPricingTargetRequest {
    pub fn new(region: impl Into<String>, profile: Option<String>) -> Self {
        Self {
            region: region.into(),
            profile,
            endpoint_override: None,
        }
    }
}

/// Request-scoped factory for constructing live cloud pricing adapters without global credentials.
pub trait CloudPricingFactoryPort: Send + Sync {
    fn is_available(&self) -> bool;

    fn build_pricing(
        &self,
        req: &CloudPricingTargetRequest,
    ) -> Result<Arc<dyn CloudPricingPort>, PortError>;
}

/// Single normalized SKU rate extracted from AWS Public Bulk Price List.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BulkSkuRate {
    pub unit: PriceUnit,
    pub unit_price_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sku_code: Option<String>,
    #[serde(default)]
    pub description: String,
}

/// Verified, serializable snapshot produced by syncing AWS Public Bulk Price List
/// (`~/.prompt2aws/pricing/aws-pricing.generated.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BulkPricingSnapshotData {
    #[serde(default = "default_snapshot_schema_version")]
    pub schema_version: u32,
    pub publication_date: String,
    pub offer_version: String,
    pub content_hash: String,
    #[serde(default)]
    pub source_urls: Vec<String>,
    /// Outer map key: AWS region code; inner map key: AWS `ServiceCode` (e.g. `AmazonEC2`).
    #[serde(default)]
    pub region_rates: BTreeMap<String, BTreeMap<String, BulkSkuRate>>,
}

const fn default_snapshot_schema_version() -> u32 {
    1
}

/// Request for syncing official AWS Public Bulk Price List offers into local offline cache.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkPricingSyncRequest {
    pub regions: Vec<String>,
    #[serde(default)]
    pub services: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url_override: Option<String>,
}

impl Default for BulkPricingSyncRequest {
    fn default() -> Self {
        Self {
            regions: vec![
                "us-east-1".to_string(),
                "ap-southeast-1".to_string(),
                "eu-west-1".to_string(),
            ],
            services: Vec::new(),
            base_url_override: None,
        }
    }
}

/// Summary of a completed official AWS bulk pricing snapshot sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkPricingSyncResult {
    pub publication_date: String,
    pub offer_version: String,
    pub regions: Vec<String>,
    pub service_count: usize,
    pub sku_count: usize,
    pub content_hash: String,
    pub snapshot_path_redacted: String,
    pub source_urls: Vec<String>,
    pub unchanged: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_services: Vec<String>,
}

/// Outbound port for loading/syncing official AWS Public Bulk Price List snapshots (Wave P1).
pub trait PricingBulkSyncPort: Send + Sync {
    fn load_cached_snapshot(&self) -> Result<Option<BulkPricingSnapshotData>, PortError>;

    fn sync_official_bulk_prices<'a>(
        &'a self,
        request: BulkPricingSyncRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<BulkPricingSyncResult, PortError>>;
}

/// Persistent quote cache port backed by SQLite v9 `pricing_quote_cache` (Wave P2).
pub trait PricingQuoteCachePort: Send + Sync {
    fn get_cached_quote(
        &self,
        service_code: &str,
        region: &str,
        filter_hash: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<PriceQuote>, PortError>;

    fn put_cached_quote(
        &self,
        service_code: &str,
        region: &str,
        filter_hash: &str,
        quote: &PriceQuote,
        fetched_at_epoch_secs: u64,
        ttl_secs: u64,
    ) -> Result<(), PortError>;
}
