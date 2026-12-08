//! Offline AWS cost estimator with snapshot provenance and optional online cloud pricing (`phase-8` §2.2).
//!
//! Pure core (zero OS, network, or runtime dependencies); runtime output only (never mutates `.p2a.yaml`).

mod offline;
mod online;

pub use offline::{
    compute_cost_delta, compute_cost_delta_with_options, estimate_architecture_cost_offline,
    estimate_offline_for_page,
};
pub use online::{estimate_online_cost, estimate_online_cost_with_options};

use std::collections::BTreeMap;

use p2a_ports::{CancellationCheck, CloudPricingPort};
use p2a_schema::ArchitectureDocument;
use serde::{Deserialize, Serialize};

use crate::ApplicationError;

pub const PRICING_ENGINE_VERSION: &str = "p2a-pricing/1";
pub const OFFLINE_PRICE_SNAPSHOT_DATE: &str = "2026-12-01";
pub const OFFLINE_PRICE_TTL_DAYS: u32 = 30;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PricingDiscrepancy {
    pub baseline_source: String,
    pub comparison_source: String,
    pub delta_monthly_usd_est: f64,
    pub delta_pct: f64,
}

/// Before/after monthly cost delta for topology patch previews (§5 B1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostDeltaReport {
    pub before_estimate: PricingReport,
    pub proposed_estimate: PricingReport,
    pub delta_monthly_usd: f64,
    pub percentage_delta: f64,
    pub assumptions_changed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeCostLine {
    pub node_id: String,
    pub label: String,
    pub service_key: String,
    pub monthly_usd_min: f64,
    pub monthly_usd_est: f64,
    pub monthly_usd_max: f64,
    pub assumption: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PricingReport {
    pub engine_version: String,
    pub price_source: String,
    pub effective_date: String,
    pub ttl_days: u32,
    pub price_table_hash: String,
    pub confidence: String,
    pub currency: String,
    pub region: String,
    pub document_id: String,
    pub document_revision: u64,
    pub topology_fingerprint: String,
    pub line_items: Vec<NodeCostLine>,
    pub totals_by_container: BTreeMap<String, f64>,
    pub total_monthly_usd_min: f64,
    pub total_monthly_usd_est: f64,
    pub total_monthly_usd_max: f64,
    pub unpriced_node_ids: Vec<String>,
    #[serde(default)]
    pub unknown_sku_node_ids: Vec<String>,
}

/// RAM-only What-If override for a single node (`WL-5` / 5B).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PricingWhatIfNodeOverride {
    #[serde(default)]
    pub sku: Option<String>,
    #[serde(default)]
    pub quantity: Option<f64>,
}

/// Page-aware and What-If estimation options (`WL-5` / 5B).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PricingEstimateOptions {
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub what_if_overrides: BTreeMap<String, PricingWhatIfNodeOverride>,
}

/// Computes the cost discrepancy between an offline baseline and an online/live pricing report (`refactor.md` §4 R9).
pub fn compare_pricing_reports(
    baseline: &PricingReport,
    comparison: &PricingReport,
) -> PricingDiscrepancy {
    let delta = round2(comparison.total_monthly_usd_est - baseline.total_monthly_usd_est);
    let pct = if baseline.total_monthly_usd_est.abs() > 0.001 {
        round2((delta / baseline.total_monthly_usd_est) * 100.0)
    } else {
        0.0
    };
    PricingDiscrepancy {
        baseline_source: baseline.price_source.clone(),
        comparison_source: comparison.price_source.clone(),
        delta_monthly_usd_est: delta,
        delta_pct: pct,
    }
}

/// Online cloud pricing estimate paired with its offline baseline and transparent discrepancy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OnlinePricingOutcome {
    pub report: PricingReport,
    pub offline_baseline: PricingReport,
    pub discrepancy: PricingDiscrepancy,
    pub live_quoted_nodes: Vec<String>,
    pub fallback_nodes: Vec<String>,
}

/// Pure application service orchestrating offline baseline & optional online cloud pricing.
#[derive(Debug, Default, Clone, Copy)]
pub struct PricingService;

impl PricingService {
    pub fn new() -> Self {
        Self
    }

    /// Computes the offline baseline cost estimate without touching any network port.
    pub fn estimate_offline(
        &self,
        doc: &ArchitectureDocument,
        region_override: Option<&str>,
    ) -> Result<PricingReport, ApplicationError> {
        estimate_architecture_cost_offline(doc, region_override)
    }

    /// Page-aware & RAM-only What-If offline pricing estimate (`WL-5` / 5B).
    pub fn estimate_offline_with_options(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
    ) -> Result<PricingReport, ApplicationError> {
        estimate_offline_for_page(doc, options)
    }

    /// Computes before/after monthly cost delta between two canonical documents.
    pub fn compute_delta(
        &self,
        before_doc: &ArchitectureDocument,
        proposed_doc: &ArchitectureDocument,
        region_override: Option<&str>,
    ) -> Result<CostDeltaReport, ApplicationError> {
        compute_cost_delta(before_doc, proposed_doc, region_override)
    }

    /// Computes before/after monthly cost delta using identical page, region, and what-if options.
    pub fn compute_delta_with_options(
        &self,
        before_doc: &ArchitectureDocument,
        proposed_doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
    ) -> Result<CostDeltaReport, ApplicationError> {
        compute_cost_delta_with_options(before_doc, proposed_doc, options)
    }

    /// Estimates monthly AWS cost via `CloudPricingPort` while preserving the offline baseline
    /// and reporting per-node live quote coverage and transparent discrepancy (`P1-3`).
    pub async fn estimate_online_cost(
        &self,
        doc: &ArchitectureDocument,
        region_override: Option<&str>,
        pricing_port: &dyn CloudPricingPort,
        cancel: &dyn CancellationCheck,
    ) -> Result<OnlinePricingOutcome, ApplicationError> {
        estimate_online_cost(doc, region_override, pricing_port, cancel).await
    }

    /// Online cloud pricing estimate that rejects unsupported `--page` or `--what-if` overrides.
    pub async fn estimate_online_cost_with_options(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
        pricing_port: &dyn CloudPricingPort,
        cancel: &dyn CancellationCheck,
    ) -> Result<OnlinePricingOutcome, ApplicationError> {
        estimate_online_cost_with_options(doc, options, pricing_port, cancel).await
    }
}

pub(super) fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
