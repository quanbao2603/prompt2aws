//! Typed MCP `outputSchema` definitions for all 45 tools (`M2-3`, `M-P1-1`).
#![allow(dead_code)]

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use super::extra::{
    DiffVersionSummarySchema, DiscoveryMergeSummarySchema, DiscoveryProvenanceSchema,
    ExportProvenanceSchema, HclValidationReportSchema, IacBundleSummarySchema,
    IacImportPreviewDetailSchema, LayoutPageSummarySchema, PageVersionDiffSchema,
    SimulationProvenanceSchema, SimulationRunSchema,
};
use super::nested::{
    AuditEventSchema, BudgetEvaluationSchema, ByokReadinessSchema, CatalogSearchHitSchema,
    DeleteImpactSchema, DocumentSummarySchema, DriftReportSummarySchema, GuardrailFindingSchema,
    GuardrailSummarySchema, ModelProfileSchema, PageMetadataSchema, PaginationMetaSchema,
    PricingSummarySchema, ProposalSummarySchema, ReviewBundleSummarySchema, ReviewHandoffSchema,
    ValidationIssueSchema, VersionSummarySchema, WorkspaceIacFileSchema,
};

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct RenderPreviewImageOutput {
    pub source_kind: String,
    pub document_id: String,
    pub proposal_id: Option<String>,
    pub document_revision: u64,
    pub page_id: String,
    pub theme: String,
    pub edge_routing: String,
    pub scale_requested: f32,
    pub scale_used: f32,
    pub scaled_down: bool,
    pub width: u32,
    pub height: u32,
    pub byte_len: usize,
    pub mime_type: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ListDocumentsOutput {
    pub documents: Vec<DocumentSummarySchema>,
    #[serde(
        rename = "nextCursor",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub next_cursor: Option<String>,
    pub pagination: PaginationMetaSchema,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ListPagesOutput {
    pub document_id: String,
    pub document_revision: u64,
    pub page_count: usize,
    pub pages: Vec<PageMetadataSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct SearchCatalogOutput {
    pub results: Vec<CatalogSearchHitSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct DuplicateDocumentOutput {
    pub status: String,
    pub source_document_id: String,
    pub document: DocumentSummarySchema,
    pub version: VersionSummarySchema,
    pub actor: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct CreateDocumentOutput {
    pub status: String,
    pub document: DocumentSummarySchema,
    pub version: VersionSummarySchema,
    pub actor: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ExportArchitectureOutput {
    pub status: String,
    pub format: String,
    pub byte_len: usize,
    pub theme: String,
    pub edge_routing: String,
    pub scale: f32,
    pub relative_path: String,
    pub output_path: String,
    pub provenance: ExportProvenanceSchema,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct RenderLayoutSummaryOutput {
    pub document_id: String,
    pub document_revision: u64,
    pub validation_errors: usize,
    pub validation_warnings: usize,
    pub pages: Vec<LayoutPageSummarySchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ValidateArchitectureOutput {
    pub document_id: String,
    pub document_revision: u64,
    pub has_errors: bool,
    pub issues: Vec<ValidationIssueSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ReviewArchitectureOutput {
    pub document_id: String,
    pub document_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    pub bundle: ReviewBundleSummarySchema,
    pub policy_guardrail_passed: bool,
    pub governance_fail_on: String,
    pub monthly_budget_advisory_mode: String,
    pub monthly_budget_enforced: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_monthly_budget_usd: Option<f64>,
    pub estimate_status: String,
    pub budget_evaluation: BudgetEvaluationSchema,
    pub monthly_budget_estimate_enforced: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ReviewAwsLiveOutput {
    pub document_id: String,
    pub document_revision: u64,
    pub region: String,
    pub bundle: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct EvaluateGuardrailsOutput {
    pub document_id: String,
    pub document_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    pub strict: bool,
    pub guardrail_passed: bool,
    pub summary: GuardrailSummarySchema,
    pub findings: Vec<GuardrailFindingSchema>,
    pub estimated_monthly_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_budget_advisory_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_budget_enforced: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_monthly_budget_usd: Option<f64>,
    pub estimate_status: String,
    pub budget_evaluation: BudgetEvaluationSchema,
    pub monthly_budget_estimate_enforced: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct GetDriftReportOutput {
    pub document_id: String,
    pub drift: DriftReportSummarySchema,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ListVersionsOutput {
    pub versions: Vec<VersionSummarySchema>,
    #[serde(
        rename = "nextCursor",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub next_cursor: Option<String>,
    pub pagination: PaginationMetaSchema,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct GetHistoryStatusOutput {
    pub document_id: String,
    pub document_revision: u64,
    pub current_version_id: Option<String>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub redo_count: usize,
    pub undo_target_version_id: Option<String>,
    pub redo_target_version_id: Option<String>,
    pub versions_count: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct DiffVersionOutput {
    pub document_id: String,
    pub live_revision: u64,
    pub version_id: String,
    pub version_revision: u64,
    pub summary: DiffVersionSummarySchema,
    pub pages: Vec<PageVersionDiffSchema>,
    pub layout_unavailable_reason: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct CommitProposalOutput {
    pub status: String,
    pub committed: bool,
    pub document: DocumentSummarySchema,
    pub version: VersionSummarySchema,
    pub actor: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ListProposalsOutput {
    pub proposals: Vec<ProposalSummarySchema>,
    pub has_more: bool,
    #[serde(
        rename = "nextCursor",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct RequestDeleteDocumentOutput {
    pub status: String,
    pub committed: bool,
    pub requires_human_approval: bool,
    pub proposal_id: String,
    pub kind: String,
    pub state_revision: u64,
    pub document_id: String,
    pub expected_document_revision: u64,
    pub delete_impact: DeleteImpactSchema,
    pub expires_at_epoch_secs: Option<u64>,
    pub approval_instructions: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_handoff: Option<ReviewHandoffSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ListAuditEventsOutput {
    pub count: usize,
    pub events: Vec<AuditEventSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ListWorkspaceIacFilesOutput {
    pub file_count: usize,
    pub files: Vec<WorkspaceIacFileSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct CompareWorkspaceDriftOutput {
    pub status: String,
    pub committed: bool,
    pub requires_approval: bool,
    pub proposal_id: String,
    pub kind: String,
    pub state_revision: u64,
    pub expires_at_epoch_secs: u64,
    pub document_id: String,
    pub document_revision: u64,
    pub base_topology_fingerprint: String,
    pub source_rel_path: String,
    pub source_kind: String,
    pub source_fingerprint: String,
    pub direction: String,
    pub comparison: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_handoff: Option<ReviewHandoffSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct AskArchitectureOutput {
    pub document_id: String,
    pub document_revision: u64,
    pub request_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub answer_markdown: String,
    pub prompt_redactions: usize,
    pub usage: Option<Value>,
    pub read_only: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ListModelProfilesOutput {
    pub profiles: Vec<ModelProfileSchema>,
    pub byok_readiness: ByokReadinessSchema,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct DistillSpecOutput {
    pub request_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub brief_markdown: String,
    pub input_chars: usize,
    pub output_chars: usize,
    pub detected_services: Vec<String>,
    pub prompt_redactions: usize,
    pub mode: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct GenerateTerraformOutput {
    pub requires_approval: bool,
    pub format: String,
    pub bundle: IacBundleSummarySchema,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct EstimatePricingOutput {
    pub pricing: PricingSummarySchema,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_monthly_budget_usd: Option<f64>,
    pub estimate_status: String,
    pub budget_evaluation: BudgetEvaluationSchema,
    pub monthly_budget_estimate_enforced: bool,
    pub monthly_budget_enforced: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct RunSimulationOutput {
    pub simulation: SimulationRunSchema,
    pub provenance: SimulationProvenanceSchema,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct GenerateSpecOutput {
    pub document_id: String,
    pub document_revision: u64,
    pub spec: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct MiniStackSandboxOutput {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploy: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teardown: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probes: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simulation: Option<SimulationRunSchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<SimulationProvenanceSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ValidateIacOutput {
    pub files_validated: usize,
    pub report: HclValidationReportSchema,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct DiscoverPreviewOutput {
    pub status: String,
    pub committed: bool,
    pub requires_approval: bool,
    pub proposal_id: Option<String>,
    pub proposal_subtype: Option<String>,
    pub state_revision: Option<u64>,
    pub expires_at_epoch_secs: Option<u64>,
    pub scan_id: String,
    pub provenance: DiscoveryProvenanceSchema,
    pub partial_failures: Vec<String>,
    pub truncated_at_limit: bool,
    pub unknown_resource_ids: Vec<String>,
    pub merge_summary: DiscoveryMergeSummarySchema,
    pub document_id: String,
    pub containers: usize,
    pub nodes: usize,
    pub edges: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_handoff: Option<ReviewHandoffSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct IacImportPreviewOutput {
    pub status: String,
    pub committed: bool,
    pub requires_approval: bool,
    pub proposal_id: Option<String>,
    pub proposal_subtype: Option<String>,
    pub state_revision: Option<u64>,
    pub expires_at_epoch_secs: Option<u64>,
    pub validation_errors: usize,
    pub preview: IacImportPreviewDetailSchema,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_handoff: Option<ReviewHandoffSchema>,
}
