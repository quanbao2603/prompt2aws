//! Pure AWS Well-Architected 6-pillar review engine and realtime security/cost guardrails.
//!
//! Architectural invariants:
//! - 100% pure Rust & `wasm32-unknown-unknown` compatible (zero network, clock, filesystem, or Tokio).
//! - Deterministic across repeated runs; missing security/cost metadata produces `Unknown`, never silent `Pass`.
//! - Never mutates `ArchitectureDocument` or executes cloud/IaC actions.

pub mod autofix;
pub mod error;
pub mod model;
pub mod report;
pub mod rules;

pub use autofix::{is_autofix_supported, propose_finding_autofix, AutoFixPlan};

pub use error::{well_architected_error_codes, WellArchitectedError};
pub use model::{
    ArchitectureFinding, ArchitectureReviewReport, Confidence, FindingEvidence, FindingSeverity,
    FindingStatus, PolicyWaiver, RemediationStep, ReviewOptions, ReviewSummary, RuleDefinition,
    WellArchitectedPillar,
};
pub use report::render_review_markdown;
pub use rules::{
    builtin_rule_catalog, evaluate_document, make_finding_id, ruleset_hash, Pillar, ReviewFinding,
    RuleEvalContext, RuleRegistry, WellArchitectedRule, ENGINE_VERSION, RULESET_VERSION,
};

use p2a_schema::ArchitectureDocument;

/// Evaluates all 6 AWS Well-Architected pillars and guardrails on a canonical document.
pub fn review_architecture(
    doc: &ArchitectureDocument,
    options: &ReviewOptions,
) -> Result<ArchitectureReviewReport, WellArchitectedError> {
    evaluate_document(doc, options)
}

/// Evaluates realtime guardrails with `strict_guardrails = true` (blocks Critical/High open findings).
pub fn evaluate_guardrails(
    doc: &ArchitectureDocument,
    mut options: ReviewOptions,
) -> Result<ArchitectureReviewReport, WellArchitectedError> {
    options.strict_guardrails = true;
    evaluate_document(doc, &options)
}
