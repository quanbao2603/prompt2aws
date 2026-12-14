//! Proposal & drift `outputSchema` definitions (`M-P1-1`).
#![allow(dead_code)]

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use super::output_schemas_extra::SourceComparisonSchema;
use super::output_schemas_nested::{
    BudgetEvaluationSchema, PageMetadataSchema, ProposalSummarySchema, ReviewHandoffSchema,
    TopologyTotalsSchema, ValidationIssueSchema,
};

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct GetProposalOutput {
    pub proposal: ProposalSummarySchema,
    pub proposal_id: String,
    pub status: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_subtype: Option<String>,
    pub document_id: String,
    pub base_revision: u64,
    pub state_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_epoch_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_handoff: Option<ReviewHandoffSchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<Vec<PageMetadataSchema>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totals: Option<TopologyTotalsSchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topology: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    #[serde(
        rename = "nextCursor",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ProposeAiEditOutput {
    pub status: String,
    pub committed: bool,
    pub requires_human_approval: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persisted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_subtype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_epoch_secs: Option<u64>,
    pub document_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_revision: Option<u64>,
    pub rounds_used: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_warnings: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflicts: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_issues: Option<Vec<ValidationIssueSchema>>,
    pub provenance: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_handoff: Option<ReviewHandoffSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct CompareSourcesOutput {
    pub status: String,
    pub document_id: String,
    pub requires_approval: bool,
    pub proposal_id: Option<String>,
    pub proposal_subtype: Option<String>,
    pub state_revision: Option<u64>,
    pub expires_at_epoch_secs: Option<u64>,
    pub comparison: SourceComparisonSchema,
    pub review_handoff: Option<ReviewHandoffSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ProposeDiagramToIacOutput {
    pub status: String,
    pub document_id: String,
    pub requires_approval: bool,
    pub proposal_id: Option<String>,
    pub kind: Option<String>,
    pub state_revision: Option<u64>,
    pub expires_at_epoch_secs: Option<u64>,
    pub proposal: Value,
    pub review_handoff: Option<ReviewHandoffSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ProposeIacToDiagramOutput {
    pub status: String,
    pub document_id: String,
    pub requires_approval: bool,
    pub proposal_id: Option<String>,
    pub proposal_subtype: Option<String>,
    pub state_revision: Option<u64>,
    pub expires_at_epoch_secs: Option<u64>,
    pub proposal: Value,
    pub review_handoff: Option<ReviewHandoffSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct PreviewFindingAutofixOutput {
    pub status: String,
    pub document_id: String,
    pub document_revision: u64,
    pub requires_approval: bool,
    pub committed: bool,
    pub proposal_id: Option<String>,
    pub proposal_subtype: Option<String>,
    pub state_revision: Option<u64>,
    pub expires_at_epoch_secs: Option<u64>,
    pub auto_fix: Value,
    pub proposed_pages: Vec<Value>,
    pub proposed_pages_truncated: bool,
    pub guardrail_preview: Value,
    pub after_layout_summary: Vec<Value>,
    pub edit_gate_fingerprint: String,
    pub review_handoff: Option<ReviewHandoffSchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_monthly_budget_usd: Option<f64>,
    pub estimate_status: String,
    pub budget_evaluation: BudgetEvaluationSchema,
    pub monthly_budget_estimate_enforced: bool,
    pub monthly_budget_enforced: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ImportPreviewOutput {
    pub status: String,
    pub committed: bool,
    pub requires_approval: bool,
    pub proposal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_subtype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_epoch_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_revision: Option<u64>,
    pub validation_errors: usize,
    pub validation_warnings: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issues: Option<Vec<ValidationIssueSchema>>,
    pub fidelity_report: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_summary: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_handoff: Option<ReviewHandoffSchema>,
}
