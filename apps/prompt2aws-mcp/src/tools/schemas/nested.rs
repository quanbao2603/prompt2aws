//! Strongly typed nested `JsonSchema` sub-objects for MCP `outputSchema` definitions (`M-P1-1`).
#![allow(dead_code)]

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct PaginationMetaSchema {
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub has_more: bool,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct DocumentSummarySchema {
    pub id: String,
    pub title: String,
    pub schema_version: u32,
    pub spec_revision: String,
    pub document_revision: u64,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub updated_at_epoch_secs: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct VersionSummarySchema {
    pub version_id: String,
    pub document_id: String,
    pub document_revision: u64,
    pub parent_version_id: Option<String>,
    pub actor: String,
    pub summary: String,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub created_at_epoch_secs: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct PageMetadataSchema {
    pub id: String,
    pub name: String,
    pub direction: String,
    pub profiles: Vec<String>,
    pub container_count: usize,
    pub node_count: usize,
    pub edge_count: usize,
    pub annotation_count: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct TopologyTotalsSchema {
    pub containers: usize,
    pub nodes: usize,
    pub edges: usize,
    pub annotations: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ValidationIssueSchema {
    pub code: String,
    pub path: String,
    pub severity: String,
    pub message: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct GuardrailSummarySchema {
    pub total_findings: usize,
    pub open_count: usize,
    pub unknown_count: usize,
    pub waived_count: usize,
    pub expired_waivers_count: usize,
    pub not_applicable_count: usize,
    pub blocking_guardrails: usize,
    pub by_severity: BTreeMap<String, usize>,
    pub by_pillar: BTreeMap<String, usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct GuardrailFindingSchema {
    pub finding_id: String,
    pub rule_id: String,
    pub pillar: String,
    pub severity: String,
    pub status: String,
    pub title: String,
    pub rationale: String,
    pub source_fingerprint: String,
    pub rule_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_waiver_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiver_note: Option<String>,
    pub autofix_available: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct EstimateCoverageSchema {
    pub estimate_status: String,
    pub priced_node_count: usize,
    pub unpriced_node_count: usize,
    pub unknown_sku_node_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_node_ids: Vec<String>,
    pub price_source: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct BudgetEvaluationSchema {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_monthly_budget_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_monthly_usd: Option<f64>,
    pub estimate_status: String,
    pub budget_evaluation: String,
    pub monthly_budget_estimate_enforced: bool,
    pub monthly_budget_enforced: bool,
    pub monthly_budget_advisory_mode: String,
    pub coverage: EstimateCoverageSchema,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct PricingSummarySchema {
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
    pub line_items: Vec<Value>,
    pub totals_by_container: BTreeMap<String, f64>,
    pub total_monthly_usd_min: f64,
    pub total_monthly_usd_est: f64,
    pub total_monthly_usd_max: f64,
    pub unpriced_node_ids: Vec<String>,
    pub unknown_sku_node_ids: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ReviewReportSchema {
    pub engine_version: String,
    pub ruleset_version: String,
    pub ruleset_hash: String,
    pub document_id: String,
    pub document_revision: u64,
    pub topology_fingerprint: String,
    pub strict_guardrails: bool,
    pub guardrail_passed: bool,
    pub summary: GuardrailSummarySchema,
    pub findings: Vec<GuardrailFindingSchema>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ReviewBundleSummarySchema {
    pub review: ReviewReportSchema,
    pub pricing: PricingSummarySchema,
    pub budget_evaluation: BudgetEvaluationSchema,
    pub markdown_report: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct CostDeltaSchema {
    pub before_estimate: PricingSummarySchema,
    pub proposed_estimate: PricingSummarySchema,
    pub delta_monthly_usd: f64,
    pub percentage_delta: f64,
    pub assumptions_changed: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct DriftReportSummarySchema {
    pub report_id: String,
    pub policy: String,
    pub diagram_id: String,
    pub diagram_revision: u64,
    pub diagram_topology_fingerprint: String,
    pub source_kind: String,
    pub source_id: String,
    pub source_fingerprint: String,
    pub items: Vec<Value>,
    pub stale_candidates: Vec<String>,
    pub in_sync_count: usize,
    pub requires_approval: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ProposalSummarySchema {
    pub proposal_id: String,
    pub target_document_id: String,
    pub is_pre_document_draft: bool,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_subtype: Option<String>,
    pub status: String,
    pub persisted_status: String,
    pub state_revision: u64,
    pub base_revision: u64,
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposer_actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer_actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executor_actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_redacted: Option<String>,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at_epoch_secs: Option<u64>,
    #[serde(default)]
    pub diff: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_metadata: Option<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ReviewHandoffSchema {
    pub schema_version: u32,
    pub requires_human_approval: bool,
    pub proposal_id: String,
    pub document_id: Option<String>,
    pub liveness_status: String,
    pub descriptor_status: String,
    pub web_canvas_url: Option<String>,
    pub cli_argv: Vec<String>,
    pub instructions: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct DeleteImpactSchema {
    pub document_id: String,
    pub document_title: String,
    pub expected_revision: u64,
    pub page_count: u64,
    pub node_count: u64,
    pub container_count: u64,
    pub edge_count: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct CatalogSearchHitSchema {
    pub id: String,
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_name: Option<String>,
    pub slug: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_entry_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aka: Option<String>,
    pub asset: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_dark: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct AuditEventSchema {
    pub event_id: String,
    pub document_id: Option<String>,
    pub actor: String,
    pub action: String,
    pub status: String,
    pub details_redacted: Value,
    pub created_at_epoch_secs: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct WorkspaceIacFileSchema {
    pub rel_path: String,
    pub extension: String,
    pub size_bytes: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ModelProfileSchema {
    pub id: String,
    pub provider_preset: String,
    pub protocol: String,
    pub model_id: String,
    pub base_url: Option<String>,
    pub configured: bool,
    pub storage_mode: String,
    pub reasoning_effort: Option<String>,
    pub max_output_tokens: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ByokReadinessSchema {
    pub providers: Value,
    pub openai_compatible_base_url: Option<String>,
}
