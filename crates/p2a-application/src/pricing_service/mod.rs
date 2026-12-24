//! Offline AWS cost estimator with snapshot provenance and optional online cloud pricing (`phase-8` §2.2).
//!
//! Pure core (zero OS, network, or runtime dependencies); runtime output only (never mutates `.p2a.yaml`).

mod catalog_meta;
mod cost_delta;
mod node_plan;
mod offline;
mod offline_bulk;
mod online;
mod online_join;
mod rates;
#[cfg(test)]
mod rates_tests;
pub(crate) mod spec_generator;
pub(crate) mod sync_plan;
mod unit_formula;
mod workload;

pub use catalog_meta::{catalog_metadata, PricingCatalogMetadata};
pub use cost_delta::{compute_cost_delta, compute_cost_delta_with_options};
pub use offline::{
    estimate_architecture_cost_offline, estimate_offline_for_page,
    estimate_offline_for_page_with_snapshot,
};
pub use online::{
    estimate_online_cost, estimate_online_cost_with_context, estimate_online_cost_with_options,
    OnlineQuoteContext,
};
pub use online_join::{build_filter_hash, catalog_slug_to_aws_service_code};
pub use rates::{aws_service_code_for_slug, BillingModel};
pub use workload::{PriceBasis, WorkloadPreset};

/// Resolve sorted unique AWS Price List service codes represented in a document.
pub fn aws_service_codes_for_document(doc: &ArchitectureDocument) -> Vec<String> {
    let mut codes = BTreeSet::new();
    for node in doc.pages.iter().flat_map(|page| page.topology.nodes.iter()) {
        let slug = node
            .catalog_ref
            .as_ref()
            .map(|catalog_ref| catalog_ref.slug.as_str())
            .unwrap_or(node.id.as_str());
        if rates::baseline_service_entry(slug)
            .is_some_and(|entry| entry.billing_model == rates::BillingModel::Free)
        {
            continue;
        }
        if let Some(code) = rates::aws_service_code_for_slug(slug) {
            codes.insert(code.to_string());
        }
    }
    codes.into_iter().collect()
}

use std::collections::{BTreeMap, BTreeSet};

use p2a_ports::{CancellationCheck, CloudPricingPort};
use p2a_schema::ArchitectureDocument;
use serde::{Deserialize, Serialize};

use crate::workspace_policy::{MONTHLY_BUDGET_ADVISORY_MODE, MONTHLY_BUDGET_ENFORCED};
use crate::ApplicationError;

pub const PRICING_ENGINE_VERSION: &str = "p2a-pricing/1";
pub const OFFLINE_PRICE_SNAPSHOT_DATE: &str = "2026-12-01";
pub const OFFLINE_PRICE_TTL_DAYS: u32 = 30;

/// Completeness of pricing coverage for an architecture cost estimate (`CORE-P1-5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstimateStatus {
    Complete,
    Partial,
    Unavailable,
}

impl EstimateStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Partial => "partial",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Shared evaluation outcome comparing an offline monthly cost estimate against `effective_monthly_budget_usd` (`CORE-P1-5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetEvaluationStatus {
    UnderLimit,
    Exceeded,
    Unavailable,
}

impl BudgetEvaluationStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnderLimit => "under_limit",
            Self::Exceeded => "exceeded",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Machine-readable coverage summary explaining why an estimate is `complete`, `partial`, or `unavailable` (`CORE-P1-5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EstimateCoverage {
    pub estimate_status: EstimateStatus,
    pub priced_node_count: usize,
    pub unpriced_node_count: usize,
    pub unknown_sku_node_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_node_ids: Vec<String>,
    pub price_source: String,
}

/// Canonical shared budget-estimate evaluation output consumed by Web, CLI, and MCP (`CORE-P1-5`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BudgetEstimateEvaluation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_monthly_budget_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_monthly_usd: Option<f64>,
    pub estimate_status: EstimateStatus,
    pub budget_evaluation: BudgetEvaluationStatus,
    /// True ONLY when `estimate_status == Complete` and a finite non-negative threshold was compared.
    pub monthly_budget_estimate_enforced: bool,
    /// Always `false` (`advisory_only` for actual cloud spend; never blocks/reserves live AWS spend).
    pub monthly_budget_enforced: bool,
    pub monthly_budget_advisory_mode: String,
    pub coverage: EstimateCoverage,
}

/// Computes `EstimateCoverage` from a `PricingReport` without ever treating missing prices as `$0`.
pub fn compute_estimate_coverage(report: &PricingReport) -> EstimateCoverage {
    let mut missing: BTreeSet<String> = BTreeSet::new();
    for id in &report.unpriced_node_ids {
        missing.insert(id.clone());
    }
    for id in &report.unknown_sku_node_ids {
        missing.insert(id.clone());
    }
    let missing_node_ids: Vec<String> = missing.into_iter().collect();
    let estimate_status = if !report.total_monthly_usd_est.is_finite()
        || report.total_monthly_usd_est < 0.0
        || (report.line_items.is_empty() && !missing_node_ids.is_empty())
    {
        EstimateStatus::Unavailable
    } else if missing_node_ids.is_empty() {
        EstimateStatus::Complete
    } else {
        EstimateStatus::Partial
    };
    EstimateCoverage {
        estimate_status,
        priced_node_count: report.line_items.len(),
        unpriced_node_count: report.unpriced_node_ids.len(),
        unknown_sku_node_count: report.unknown_sku_node_ids.len(),
        missing_node_ids,
        price_source: report.price_source.clone(),
    }
}

/// Shared pure evaluator comparing `(estimated_monthly_cost, coverage, effective_budget)` (`CORE-P1-5`).
///
/// Invariants:
/// - `monthly_budget_estimate_enforced` is `true` ONLY when `estimate_status == Complete` AND
///   a valid finite non-negative `effective_budget_usd` was actually compared.
/// - Incomplete (`Partial`/`Unavailable`) pricing NEVER returns `UnderLimit` and NEVER sets
///   `monthly_budget_estimate_enforced = true`.
/// - `monthly_budget_enforced` is ALWAYS `false` (`advisory_only` for actual cloud spend).
pub fn evaluate_budget_estimate(
    estimated_monthly_usd: Option<f64>,
    coverage: EstimateCoverage,
    effective_budget_usd: Option<f64>,
) -> BudgetEstimateEvaluation {
    let valid_budget = effective_budget_usd.filter(|b| b.is_finite() && *b >= 0.0);
    let valid_est = estimated_monthly_usd.filter(|e| e.is_finite() && *e >= 0.0);
    let (budget_evaluation, estimate_enforced) =
        match (valid_budget, valid_est, coverage.estimate_status) {
            (Some(budget), Some(est), EstimateStatus::Complete) => {
                let status = if est > budget {
                    BudgetEvaluationStatus::Exceeded
                } else {
                    BudgetEvaluationStatus::UnderLimit
                };
                (status, true)
            }
            (Some(budget), Some(est), EstimateStatus::Partial) => {
                // Known partial spend already exceeding ceiling is reported as `Exceeded`,
                // while `<= budget` remains `Unavailable` (never falsely passing partial estimates).
                let status = if est > budget {
                    BudgetEvaluationStatus::Exceeded
                } else {
                    BudgetEvaluationStatus::Unavailable
                };
                (status, false)
            }
            _ => (BudgetEvaluationStatus::Unavailable, false),
        };
    BudgetEstimateEvaluation {
        effective_monthly_budget_usd: valid_budget,
        estimated_monthly_usd: valid_est,
        estimate_status: coverage.estimate_status,
        budget_evaluation,
        monthly_budget_estimate_enforced: estimate_enforced,
        monthly_budget_enforced: MONTHLY_BUDGET_ENFORCED,
        monthly_budget_advisory_mode: MONTHLY_BUDGET_ADVISORY_MODE.to_string(),
        coverage,
    }
}

/// Convenience wrapper evaluating an offline/online `PricingReport` against `effective_budget_usd`.
pub fn evaluate_budget_against_pricing(
    report: &PricingReport,
    effective_budget_usd: Option<f64>,
) -> BudgetEstimateEvaluation {
    let coverage = compute_estimate_coverage(report);
    let est = report
        .total_monthly_usd_est
        .is_finite()
        .then_some(report.total_monthly_usd_est);
    evaluate_budget_estimate(est, coverage, effective_budget_usd)
}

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sku: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_monthly_usd: Option<f64>,
    pub monthly_usd_min: f64,
    pub monthly_usd_est: f64,
    pub monthly_usd_max: f64,
    pub assumption: String,
    #[serde(default)]
    pub price_basis: PriceBasis,
    #[serde(default)]
    pub billing_unit: String,
    #[serde(default)]
    pub formula_breakdown: String,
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
    #[serde(default)]
    pub workload_preset: WorkloadPreset,
    #[serde(default)]
    pub force_refresh: bool,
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

    /// Evaluates a `PricingReport` against `effective_budget_usd` using the shared `CORE-P1-5` contract.
    pub fn evaluate_budget(
        &self,
        report: &PricingReport,
        effective_budget_usd: Option<f64>,
    ) -> BudgetEstimateEvaluation {
        evaluate_budget_against_pricing(report, effective_budget_usd)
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
