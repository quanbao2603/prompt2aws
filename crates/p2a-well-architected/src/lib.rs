//! Pure AWS Well-Architected 6-pillar review engine and realtime security/cost guardrails.
//!
//! Architectural invariants:
//! - 100% pure core Rust (zero OS, network, clock, filesystem, or Tokio dependencies).
//! - Deterministic across repeated runs; missing security/cost metadata produces `Unknown`, never silent `Pass`.
//! - Never mutates `ArchitectureDocument` or executes cloud/IaC actions.

pub mod autofix;
mod classifiers;
pub mod error;
pub(crate) mod iam_policy;
pub(crate) mod meta;
pub mod model;
pub mod pr_comment;
pub(crate) mod predicates;
pub mod report;
pub mod rules;

pub use autofix::{AutoFixContext, AutoFixPlan};

pub use error::{well_architected_error_codes, WellArchitectedError};
pub use model::{
    is_safe_aws_doc_url, ArchitectureFinding, ArchitectureReviewReport, AwsAuthorityRef,
    Confidence, EvaluationScope, FindingEvidence, FindingSeverity, FindingSource, FindingStatus,
    PolicyWaiver, RemediationStep, ReviewOptions, ReviewSummary, RuleDefinition,
    WellArchitectedPillar,
};
pub use pr_comment::{
    aggregate_pr_review_summary, decide_pillar_status, format_pr_comment_markdown,
    render_pr_comment, render_single_review_pr_comment, sanitize_markdown_cell, severity_rank,
    PillarSummary, PillarSummaryStatus, PrBlockingFinding, PrReviewDocument, PrReviewEntry,
    PrReviewSummary, MAX_PR_COMMENT_BYTES, PILLARS, PR_COMMENT_MARKER,
};
pub use report::render_review_markdown;
pub use rules::{
    builtin_rule_catalog, evaluate_document, evaluate_document_with_catalog, is_autofix_supported,
    make_finding_id, propose_finding_autofix, propose_finding_autofix_with_catalog, ruleset_hash,
    AutoFixEligibilityContext, Pillar, ReviewFinding, RuleEvalContext, RuleRegistry,
    WellArchitectedRule, ENGINE_VERSION, RULESET_VERSION,
};

use p2a_catalog::CatalogRegistry;
use p2a_schema::ArchitectureDocument;

/// Evaluates all 6 AWS Well-Architected pillars and guardrails on a canonical document.
pub fn review_architecture(
    doc: &ArchitectureDocument,
    options: &ReviewOptions,
) -> Result<ArchitectureReviewReport, WellArchitectedError> {
    evaluate_document(doc, options)
}

/// Evaluates all 6 AWS Well-Architected pillars and guardrails using an explicit [`CatalogRegistry`] (`S3-1`).
pub fn review_architecture_with_catalog(
    doc: &ArchitectureDocument,
    options: &ReviewOptions,
    catalog: &CatalogRegistry,
) -> Result<ArchitectureReviewReport, WellArchitectedError> {
    evaluate_document_with_catalog(doc, options, catalog)
}

/// Evaluates realtime guardrails with `strict_guardrails = true` (blocks Critical/High open findings).
pub fn evaluate_guardrails(
    doc: &ArchitectureDocument,
    mut options: ReviewOptions,
) -> Result<ArchitectureReviewReport, WellArchitectedError> {
    options.strict_guardrails = true;
    evaluate_document(doc, &options)
}

/// Evaluates realtime guardrails (`strict_guardrails = true`) using an explicit [`CatalogRegistry`] (`S3-1`).
pub fn evaluate_guardrails_with_catalog(
    doc: &ArchitectureDocument,
    mut options: ReviewOptions,
    catalog: &CatalogRegistry,
) -> Result<ArchitectureReviewReport, WellArchitectedError> {
    options.strict_guardrails = true;
    evaluate_document_with_catalog(doc, &options, catalog)
}
