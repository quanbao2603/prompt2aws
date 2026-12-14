//! Additional nested & polymorphic MCP `outputSchema` definitions (`M-P1-1`).
#![allow(dead_code)]

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use super::output_schemas_nested::{
    BudgetEvaluationSchema, CostDeltaSchema, DriftReportSummarySchema, PageMetadataSchema,
    ReviewHandoffSchema, TopologyTotalsSchema, ValidationIssueSchema, VersionSummarySchema,
};

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct SourceComparisonSchema {
    pub import_preview: Value,
    pub drift: DriftReportSummarySchema,
    pub source_to_diagram_proposal: Value,
    pub diagram_to_iac_proposal: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct LayoutPageSummarySchema {
    pub page_id: String,
    pub mode: String,
    pub bounds: Value,
    pub topology_fingerprint: String,
    pub stats: Value,
    pub quality: Value,
    pub container_count: usize,
    pub node_count: usize,
    pub edge_count: usize,
    pub element_preview: Vec<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ExportProvenanceSchema {
    pub exporter_version: String,
    pub document_id: String,
    pub document_revision: u64,
    pub page_id: String,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub layout_version: u32,
    pub options_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_content_hash: Option<String>,
    pub asset_mode: String,
    pub icons_embedded: usize,
    pub icons_fallback: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct IacBundleSummarySchema {
    pub provenance: Value,
    pub files: BTreeMap<String, String>,
    pub mapped_resources: Vec<String>,
    pub unmapped_ids: Vec<String>,
    pub warnings: Vec<Value>,
    pub requires_approval: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct DiffVersionSummarySchema {
    pub added_pages: Vec<String>,
    pub removed_pages: Vec<String>,
    pub updated_pages: Vec<String>,
    pub added_nodes: usize,
    pub removed_nodes: usize,
    pub updated_nodes: usize,
    pub added_containers: usize,
    pub removed_containers: usize,
    pub updated_containers: usize,
    pub added_edges: usize,
    pub removed_edges: usize,
    pub updated_edges: usize,
    pub layout_only_nodes: usize,
    pub layout_only_containers: usize,
    pub layout_only_edges: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct PageVersionDiffSchema {
    pub page_id: String,
    pub page_name: String,
    pub status: String,
    pub added_node_ids: Vec<String>,
    pub removed_node_ids: Vec<String>,
    pub updated_node_ids: Vec<String>,
    pub added_container_ids: Vec<String>,
    pub removed_container_ids: Vec<String>,
    pub updated_container_ids: Vec<String>,
    pub added_edge_ids: Vec<String>,
    pub removed_edge_ids: Vec<String>,
    pub updated_edge_ids: Vec<String>,
    pub layout_only_node_ids: Vec<String>,
    pub layout_only_container_ids: Vec<String>,
    pub layout_only_edge_ids: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct SimulationRunSchema {
    pub run_id: String,
    pub document_id: String,
    pub document_revision: u64,
    pub mode: String,
    pub status: String,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub metrics: Option<BTreeMap<String, Value>>,
    #[serde(default)]
    pub traces: Option<Vec<Value>>,
    #[serde(default)]
    pub errors: Option<Vec<String>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct SimulationProvenanceSchema {
    pub engine_version: String,
    pub document_id: String,
    pub document_revision: u64,
    pub topology_fingerprint: String,
    pub catalog_content_hash: String,
    pub seed: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct HclValidationReportSchema {
    pub valid: bool,
    pub mode: String,
    pub files_hashes: BTreeMap<String, String>,
    pub block_count: usize,
    pub resource_addresses: Vec<String>,
    pub diagnostics: Vec<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct DiscoveryProvenanceSchema {
    pub scan_id: String,
    pub target_kind: String,
    pub region: String,
    pub account_alias: Option<String>,
    pub catalog_content_hash: String,
    pub scanned_at_epoch_secs: u64,
    pub truncated_at_limit: bool,
    pub capabilities_snapshot: BTreeMap<String, Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct DiscoveryMergeSummarySchema {
    pub matched_existing_nodes: Vec<String>,
    pub added_nodes: Vec<String>,
    pub stale_candidates: Vec<String>,
    pub preserved_pinned_overrides: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct IacImportPreviewDetailSchema {
    pub source_kind: String,
    pub source_id: String,
    pub document: Value,
    pub mapped_count: usize,
    pub unknown_resources: Vec<Value>,
    pub warnings: Vec<Value>,
    pub validation: Option<HclValidationReportSchema>,
    pub requires_approval: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct GetTopologyOutput {
    pub document_id: String,
    pub document_revision: u64,
    pub page_id: String,
    pub page_metadata: PageMetadataSchema,
    pub pages: Vec<PageMetadataSchema>,
    pub topology_fingerprint: String,
    pub totals: TopologyTotalsSchema,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topology: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_section: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub returned: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_more: Option<bool>,
    #[serde(
        rename = "nextCursor",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ProposeTopologyPatchOutput {
    pub status: String,
    pub committed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_human_approval: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_warnings: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_delta: Option<CostDeltaSchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guardrail_findings_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guardrail_passed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_monthly_budget_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_evaluation: Option<BudgetEvaluationSchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_budget_estimate_enforced: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_budget_enforced: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_handoff: Option<ReviewHandoffSchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issues: Option<Vec<ValidationIssueSchema>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct GenerateArchitecturePreviewOutput {
    pub status: String,
    pub committed: bool,
    pub requires_human_approval: bool,
    pub proposal_id: Option<String>,
    pub kind: String,
    pub state_revision: u64,
    pub expires_at_epoch_secs: Option<u64>,
    pub document_id: String,
    pub base_revision: u64,
    pub base_topology_fingerprint: String,
    pub provider_id: String,
    pub model_id: String,
    pub prompt_source_digest: String,
    pub prompt_redactions: usize,
    pub total_pages: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paginated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blueprint_summary: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage_report: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_spec_provenance: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_errors: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_warnings: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blueprint: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_handoff: Option<ReviewHandoffSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct RequestRestoreVersionOutput {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub committed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_human_approval: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_epoch_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_version_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_handoff: Option<ReviewHandoffSchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<VersionSummarySchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_version_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ProposePageChangeOutput {
    pub status: String,
    pub committed: bool,
    pub requires_human_approval: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persisted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issues: Option<Vec<ValidationIssueSchema>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_destructive_deletes: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_warnings: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_handoff: Option<ReviewHandoffSchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_instructions: Option<String>,
}
