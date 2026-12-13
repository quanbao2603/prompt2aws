//! Typed MCP `outputSchema` definitions for `2026-07-28` single-shape tools (`M2-3`).
#![allow(dead_code)]

use schemars::gen::SchemaGenerator;
use schemars::schema::{ArrayValidation, InstanceType, Schema, SchemaObject, SingleOrVec};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

fn object_schema_obj(nullable: bool) -> SchemaObject {
    let instance_type = if nullable {
        SingleOrVec::Vec(vec![InstanceType::Object, InstanceType::Null])
    } else {
        SingleOrVec::Single(Box::new(InstanceType::Object))
    };
    SchemaObject {
        instance_type: Some(instance_type),
        ..Default::default()
    }
}

fn any_object_schema(_: &mut SchemaGenerator) -> Schema {
    Schema::Object(object_schema_obj(false))
}

fn nullable_object_schema(_: &mut SchemaGenerator) -> Schema {
    Schema::Object(object_schema_obj(true))
}

fn object_array_schema(_: &mut SchemaGenerator) -> Schema {
    Schema::Object(SchemaObject {
        instance_type: Some(SingleOrVec::Single(Box::new(InstanceType::Array))),
        array: Some(Box::new(ArrayValidation {
            items: Some(SingleOrVec::Single(Box::new(Schema::Object(
                object_schema_obj(false),
            )))),
            ..Default::default()
        })),
        ..Default::default()
    })
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct PaginationMetaSchema {
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub has_more: bool,
    pub next_cursor: Option<String>,
}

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
    #[schemars(schema_with = "object_array_schema")]
    pub documents: Vec<Value>,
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
    #[schemars(schema_with = "object_array_schema")]
    pub pages: Vec<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct SearchCatalogOutput {
    #[schemars(schema_with = "object_array_schema")]
    pub results: Vec<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct DuplicateDocumentOutput {
    pub status: String,
    pub source_document_id: String,
    #[schemars(schema_with = "any_object_schema")]
    pub document: Value,
    #[schemars(schema_with = "any_object_schema")]
    pub version: Value,
    pub actor: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct CreateDocumentOutput {
    pub status: String,
    #[schemars(schema_with = "any_object_schema")]
    pub document: Value,
    #[schemars(schema_with = "any_object_schema")]
    pub version: Value,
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
    #[schemars(schema_with = "any_object_schema")]
    pub provenance: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct RenderLayoutSummaryOutput {
    pub document_id: String,
    pub document_revision: u64,
    pub validation_errors: usize,
    pub validation_warnings: usize,
    #[schemars(schema_with = "object_array_schema")]
    pub pages: Vec<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ValidateArchitectureOutput {
    pub document_id: String,
    pub document_revision: u64,
    pub has_errors: bool,
    #[schemars(schema_with = "object_array_schema")]
    pub issues: Vec<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ReviewArchitectureOutput {
    pub document_id: String,
    pub document_revision: u64,
    #[schemars(schema_with = "any_object_schema")]
    pub bundle: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct EvaluateGuardrailsOutput {
    pub document_id: String,
    pub document_revision: u64,
    pub strict: bool,
    pub guardrail_passed: bool,
    #[schemars(schema_with = "any_object_schema")]
    pub summary: Value,
    #[schemars(schema_with = "object_array_schema")]
    pub findings: Vec<Value>,
    pub estimated_monthly_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_budget_advisory_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_budget_enforced: Option<bool>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct GetDriftReportOutput {
    pub document_id: String,
    #[schemars(schema_with = "any_object_schema")]
    pub drift: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ListVersionsOutput {
    #[schemars(schema_with = "object_array_schema")]
    pub versions: Vec<Value>,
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
    #[schemars(schema_with = "any_object_schema")]
    pub summary: Value,
    #[schemars(schema_with = "object_array_schema")]
    pub pages: Vec<Value>,
    pub layout_unavailable_reason: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct CommitProposalOutput {
    pub status: String,
    pub committed: bool,
    #[schemars(schema_with = "any_object_schema")]
    pub document: Value,
    #[schemars(schema_with = "any_object_schema")]
    pub version: Value,
    pub actor: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ListProposalsOutput {
    #[schemars(schema_with = "object_array_schema")]
    pub proposals: Vec<Value>,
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
    pub document_id: String,
    pub expected_document_revision: u64,
    #[schemars(schema_with = "any_object_schema")]
    pub delete_impact: Value,
    pub expires_at_epoch_secs: Option<u64>,
    pub approval_instructions: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "nullable_object_schema")]
    pub review_handoff: Option<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ListAuditEventsOutput {
    pub count: usize,
    #[schemars(schema_with = "object_array_schema")]
    pub events: Vec<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ListWorkspaceIacFilesOutput {
    pub file_count: usize,
    #[schemars(schema_with = "object_array_schema")]
    pub files: Vec<Value>,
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
    #[schemars(schema_with = "any_object_schema")]
    pub comparison: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "nullable_object_schema")]
    pub review_handoff: Option<Value>,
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
    #[schemars(schema_with = "nullable_object_schema")]
    pub usage: Value,
    pub read_only: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ListModelProfilesOutput {
    #[schemars(schema_with = "object_array_schema")]
    pub profiles: Vec<Value>,
    #[schemars(schema_with = "any_object_schema")]
    pub byok_readiness: Value,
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
    #[schemars(schema_with = "any_object_schema")]
    pub bundle: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct EstimatePricingOutput {
    #[schemars(schema_with = "any_object_schema")]
    pub pricing: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct RunSimulationOutput {
    #[schemars(schema_with = "any_object_schema")]
    pub simulation: Value,
    #[schemars(schema_with = "any_object_schema")]
    pub provenance: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct ValidateIacOutput {
    pub files_validated: usize,
    #[schemars(schema_with = "any_object_schema")]
    pub report: Value,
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
    #[schemars(schema_with = "any_object_schema")]
    pub provenance: Value,
    pub partial_failures: Vec<String>,
    pub truncated_at_limit: bool,
    pub unknown_resource_ids: Vec<String>,
    #[schemars(schema_with = "any_object_schema")]
    pub merge_summary: Value,
    pub document_id: String,
    pub containers: usize,
    pub nodes: usize,
    pub edges: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "nullable_object_schema")]
    pub review_handoff: Option<Value>,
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
    #[schemars(schema_with = "any_object_schema")]
    pub preview: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "nullable_object_schema")]
    pub review_handoff: Option<Value>,
}
