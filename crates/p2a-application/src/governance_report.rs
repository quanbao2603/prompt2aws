//! Unified SARIF 2.1.0 & `< 4 KiB` PR review summary report service (`S2-7`).
//!
//! Wraps pure core `p2a_export::sarif` and `p2a_well_architected::pr_comment` so CLI `ci check`,
//! `eca sarif`, `eca review`, and `eca batch` call one canonical application report builder.

use p2a_export::sarif::{
    build_batch_sarif_report, build_sarif_report_with_budget, doc_artifact_uri,
    sanitize_relative_artifact_uri, SarifBatchItem, SarifBatchReview, SarifBudgetSummary,
    SarifReport, SarifReviewInput,
};
use p2a_well_architected::pr_comment::{
    render_pr_comment, render_single_review_pr_comment, PrReviewDocument, PrReviewEntry,
};

use crate::governance_service::ArchitectureReviewBundle;
use crate::pricing_service::{compute_estimate_coverage, BudgetEstimateEvaluation, PricingReport};
use crate::workspace_policy::MONTHLY_BUDGET_ENFORCED;

/// Application service orchestrating single-document and batch SARIF 2.1.0 & PR comment formatting.
#[derive(Debug, Default, Clone, Copy)]
pub struct GovernanceReportService;

impl GovernanceReportService {
    pub fn new() -> Self {
        Self
    }

    pub fn doc_artifact_uri(document_id: &str) -> String {
        doc_artifact_uri(document_id)
    }

    pub fn sanitize_artifact_uri(raw_path: &str, fallback_filename: &str) -> String {
        sanitize_relative_artifact_uri(raw_path, fallback_filename)
    }

    fn budget_summary(
        pricing: &PricingReport,
        eval: &BudgetEstimateEvaluation,
        effective_monthly_budget_usd: Option<f64>,
        monthly_budget_enforced: bool,
    ) -> SarifBudgetSummary {
        let coverage = compute_estimate_coverage(pricing);
        SarifBudgetSummary {
            effective_monthly_budget_usd,
            estimate_status: coverage.estimate_status.as_str().to_string(),
            monthly_budget_estimate_enforced: false,
            monthly_budget_enforced,
            budget_evaluation: serde_json::to_value(eval).ok(),
        }
    }

    /// Builds a canonical SARIF 2.1.0 report for one `ArchitectureReviewBundle` + optional budget metadata.
    pub fn build_bundle_sarif(
        &self,
        bundle: &ArchitectureReviewBundle,
        artifact_uri: &str,
        effective_monthly_budget_usd: Option<f64>,
        monthly_budget_enforced: bool,
    ) -> SarifReport {
        let budget = Self::budget_summary(
            &bundle.pricing,
            &bundle.budget_evaluation,
            effective_monthly_budget_usd,
            monthly_budget_enforced,
        );
        let input = SarifReviewInput::new(&bundle.review, artifact_uri).with_budget(budget);
        build_sarif_report_with_budget(&input)
    }

    /// Builds a batch SARIF 2.1.0 report across multiple reviewed bundles and/or read errors.
    pub fn build_batch_bundle_sarif(
        &self,
        entries: &[(&str, Result<&ArchitectureReviewBundle, &str>)],
        monthly_budget_usd: Option<f64>,
    ) -> SarifReport {
        let items: Vec<SarifBatchItem<'_>> = entries
            .iter()
            .map(|&(artifact_uri, res)| SarifBatchItem {
                artifact_uri,
                outcome: match res {
                    Ok(bundle) => Ok(SarifBatchReview::new(&bundle.review).with_budget(
                        Self::budget_summary(
                            &bundle.pricing,
                            &bundle.budget_evaluation,
                            monthly_budget_usd,
                            MONTHLY_BUDGET_ENFORCED,
                        ),
                    )),
                    Err(err) => Err(err),
                },
            })
            .collect();

        build_batch_sarif_report(&items, MONTHLY_BUDGET_ENFORCED)
    }

    /// Renders a bounded `< 4 KiB` Markdown PR review comment for a single bundle.
    pub fn render_single_bundle_pr_comment(
        &self,
        bundle: &ArchitectureReviewBundle,
        artifact_uri: &str,
        budget_usd: Option<f64>,
        passed: bool,
    ) -> String {
        render_single_review_pr_comment(
            &bundle.review,
            artifact_uri,
            Some(bundle.pricing.total_monthly_usd_est),
            budget_usd,
            passed,
        )
    }

    /// Renders a bounded `< 4 KiB` Markdown PR review summary across batch review results.
    pub fn render_batch_pr_comment(
        &self,
        entries: &[(&str, Result<&ArchitectureReviewBundle, &str>)],
        target_label: &str,
        budget_usd: Option<f64>,
        passed: bool,
    ) -> String {
        let pr_entries: Vec<PrReviewEntry<'_>> = entries
            .iter()
            .map(|&(uri, res)| match res {
                Ok(bundle) => PrReviewEntry::ok(
                    uri,
                    PrReviewDocument {
                        report: &bundle.review,
                        estimated_monthly_usd: Some(bundle.pricing.total_monthly_usd_est),
                    },
                ),
                Err(err) => PrReviewEntry::err(uri, err),
            })
            .collect();
        render_pr_comment(&pr_entries, target_label, budget_usd, passed)
    }
}
