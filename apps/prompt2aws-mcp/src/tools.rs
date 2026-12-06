//! MCP tool definitions with JSON Schemas auto-generated from Rust types via `schemars`.
//!
//! Exposes 26 versioned tools (`x-p2a-schema-version = 1`): 10 core document/patch/preview/export tools,
//! 6 Sprint 3 Workbench & Creation tools (`T3.1`), and 10 Executable Cloud Architecture (`ECA-7` + AutoFix)
//! Well-Architected, IaC Verification/Import, and Drift/Bi-directional Sync tools.

use schemars::{schema_for, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MCP_TOOL_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolDescriptor {
    pub name: String,
    pub description: String,
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
    #[serde(rename = "x-p2a-schema-version")]
    pub schema_version: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListDocumentsArgs {
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetTopologyArgs {
    pub document_id: String,
    #[serde(default)]
    pub page_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchCatalogArgs {
    pub query: String,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateArchitectureArgs {
    pub document_id: String,
    #[serde(default)]
    pub strict_aws: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposeTopologyPatchArgs {
    pub document_id: String,
    /// Raw JSON string representing a `TopologyPatch` (strictly screened by `parse_ai_wire_response`).
    pub patch_json: String,
}

/// Tool #26 (`Wave B7-3`): Generate a validated single- or multi-page architecture preview
/// (persists pending proposal in `runtime_runs` with 15m TTL; never auto-commits or returns approval secrets).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GenerateArchitecturePreviewArgs {
    pub prompt: String,
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub document_title: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub spec_mode: Option<String>,
    #[serde(default)]
    pub max_pages: Option<u8>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    #[serde(default)]
    pub page_index: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommitProposalArgs {
    pub document_id: String,
    pub proposal_id: String,
    pub expected_document_revision: u64,
    #[serde(default)]
    pub approval_token_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExportArchitectureArgs {
    pub document_id: String,
    /// Target format: `svg | png | drawio | mermaid`.
    pub format: String,
    /// Workspace-relative output path (absolute paths and `..` traversal are rejected).
    pub out_relative_path: String,
    #[serde(default)]
    pub page_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListVersionsArgs {
    pub document_id: String,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RequestRestoreVersionArgs {
    pub document_id: String,
    pub version_id: String,
    pub expected_document_revision: u64,
    #[serde(default)]
    pub approval_token_id: Option<String>,
}

/// Sprint 3 (T3.1) Tool #10: Create a blank or AWS-sample architecture document.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateDocumentArgs {
    /// Optional document ID (defaults to sample ID or generated slug).
    #[serde(default)]
    pub document_id: Option<String>,
    /// Human-readable architecture title.
    #[serde(default)]
    pub title: Option<String>,
    /// Template: `blank | aws_workload_discovery | logical_architecture | shorthand_single_page`.
    #[serde(default)]
    pub sample_id: Option<String>,
}

/// Sprint 3 (T3.1) Tool #11: Generate deterministic offline Terraform HCL preview.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GenerateTerraformArgs {
    pub document_id: String,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub strict_aws: bool,
}

/// Sprint 3 (T3.1) Tool #12: Run offline AWS monthly cost estimate.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct EstimatePricingArgs {
    pub document_id: String,
    #[serde(default)]
    pub region: Option<String>,
}

/// Sprint 3 (T3.1) Tool #13: Run bounded discrete-event simulation.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunSimulationArgs {
    pub document_id: String,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub seed: Option<u64>,
    #[serde(default)]
    pub initial_requests: Option<u32>,
    #[serde(default)]
    pub max_events: Option<u64>,
}

/// Sprint 3 (T3.1) Tool #14: Read-only cloud discovery preview (`requires_approval: true`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct DiscoverPreviewArgs {
    /// Target: `mock | ministack | ministack-live | aws-live`.
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    /// Optional AWS CLI profile name (`[A-Za-z0-9_.-]{1,64}`) for `aws-live` discovery.
    #[serde(default)]
    pub profile: Option<String>,
    /// Optional AWS service slugs to discover (empty = all supported services).
    #[serde(default)]
    pub requested_services: Option<Vec<String>>,
    /// Optional loopback MiniStack HTTP endpoint (`http://127.0.0.1:4566`, `localhost`, or `[::1]`).
    #[serde(default)]
    pub ministack_endpoint: Option<String>,
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub merge_into_document_id: Option<String>,
}

/// Sprint 3 (T3.1) Tool #15: Compute layout quality summary (bounds + hard/soft metrics).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RenderLayoutSummaryArgs {
    pub document_id: String,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub strict_aws: bool,
}

/// ECA-7 Tool #16: 6-pillar AWS Well-Architected & Guardrails review (read-only).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewArchitectureArgs {
    pub document_id: String,
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    #[serde(default)]
    pub include_not_applicable: bool,
}

/// ECA-7 Tool #17: Strict Security & Cost Guardrails evaluation (read-only).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct EvaluateGuardrailsArgs {
    pub document_id: String,
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    #[serde(default)]
    pub strict: Option<bool>,
}

/// ECA-7 Tool #18: Pure offline HCL static & security validator (never runs terraform apply).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateIacArgs {
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub hcl_content: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
}

/// ECA-7 Tool #19: Preview Terraform HCL or `terraform show -json` import (`requires_approval: true`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportIacPreviewArgs {
    /// `"terraform"` or `"tfjson"`.
    pub source_kind: String,
    #[serde(default)]
    pub source_id: Option<String>,
    pub content: String,
}

/// ECA-7 Tool #20: Preview CloudFormation or synthesized AWS CDK template import (`requires_approval: true`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportCloudFormationPreviewArgs {
    #[serde(default)]
    pub source_id: Option<String>,
    pub template_content: String,
}

/// ECA-7 Tool #21: Compare diagram against external IaC source and return drift + directional proposals.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareSourcesArgs {
    pub document_id: String,
    /// `"terraform"` | `"tfjson"` | `"cloudformation"`.
    pub source_kind: String,
    #[serde(default)]
    pub source_id: Option<String>,
    pub content: String,
    #[serde(default)]
    pub policy: Option<String>,
}

/// ECA-7 Tool #22: Generate approval-gated Diagram -> IaC patch proposal.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposeDiagramToIacArgs {
    pub document_id: String,
    pub source_kind: String,
    #[serde(default)]
    pub source_id: Option<String>,
    pub content: String,
}

/// ECA-7 Tool #23: Generate approval-gated IaC -> Diagram TopologyPatch proposal (preserves pins & stale candidates).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposeIacToDiagramArgs {
    pub document_id: String,
    pub source_kind: String,
    #[serde(default)]
    pub source_id: Option<String>,
    pub content: String,
}

/// ECA-7 Tool #24: Compute read-only DriftReport between canonical diagram and an IaC source.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetDriftReportArgs {
    pub document_id: String,
    pub source_kind: String,
    #[serde(default)]
    pub source_id: Option<String>,
    pub content: String,
    #[serde(default)]
    pub policy: Option<String>,
}

/// U2-B Tool #25: Preview a deterministic 1-click Well-Architected Auto-Fix (`requires_approval: true`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PreviewFindingAutofixArgs {
    pub document_id: String,
    pub finding_id: String,
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
}

fn schema_value<T: JsonSchema>() -> Value {
    serde_json::to_value(schema_for!(T)).unwrap_or_else(|_| serde_json::json!({ "type": "object" }))
}

fn tool_desc<T: JsonSchema>(name: &str, description: &str) -> McpToolDescriptor {
    McpToolDescriptor {
        name: name.to_string(),
        description: description.to_string(),
        input_schema: schema_value::<T>(),
        schema_version: MCP_TOOL_SCHEMA_VERSION,
    }
}

fn core_tools() -> Vec<McpToolDescriptor> {
    vec![
        tool_desc::<ListDocumentsArgs>(
            "p2a_list_documents",
            "List architecture documents stored in the local SQLite workspace (read-only).",
        ),
        tool_desc::<GetTopologyArgs>(
            "p2a_get_topology",
            "Read semantic topology and topology_fingerprint for a document (strips layout_overrides and raw XML).",
        ),
        tool_desc::<SearchCatalogArgs>(
            "p2a_search_catalog",
            "Search AWS Architecture Icons catalog by service alias, acronym, or slug.",
        ),
        tool_desc::<ValidateArchitectureArgs>(
            "p2a_validate_architecture",
            "Run 4-layer p2a-validator (schema, catalog, AWS scope, best practices) on a document.",
        ),
        tool_desc::<ProposeTopologyPatchArgs>(
            "p2a_propose_topology_patch",
            "Validate and preview a semantic TopologyPatch via wire firewall + Edit Gate (persists pending_approval proposal in SQLite for human approval via Local Web UI or CLI; never returns approval secret or auto-commits).",
        ),
        tool_desc::<GenerateArchitecturePreviewArgs>(
            "p2a_generate_architecture_preview",
            "Generate a validated single- or multi-page AWS architecture preview from a prompt/PRD (persists pending_approval proposal in runtime_runs with 15m TTL; bounded <= 256 KiB response; never auto-commits or returns approval secrets).",
        ),
        tool_desc::<CommitProposalArgs>(
            "p2a_commit_proposal",
            "Commit a human-approved proposal (status=approved_by_human) after verifying its cryptographic HMAC approval token and Edit Gate (survives MCP restarts; rejects pending_approval self-approval and replays).",
        ),
        tool_desc::<ExportArchitectureArgs>(
            "p2a_export_architecture",
            "Export a validated document to SVG/PNG/Draw.io/Mermaid inside the allowlisted workspace.",
        ),
        tool_desc::<ListVersionsArgs>(
            "p2a_list_versions",
            "List immutable version history snapshots for a document (read-only).",
        ),
        tool_desc::<RequestRestoreVersionArgs>(
            "p2a_request_restore_version",
            "Request restoring a historical snapshot (persists pending_approval request for human approval via Local Web UI or CLI; executes only after human approval and cryptographic token verification).",
        ),
    ]
}

fn workbench_tools() -> Vec<McpToolDescriptor> {
    vec![
        tool_desc::<CreateDocumentArgs>(
            "p2a_create_document",
            "Create a new blank or Golden AWS sample architecture document in the local SQLite workspace.",
        ),
        tool_desc::<GenerateTerraformArgs>(
            "p2a_generate_terraform",
            "Generate deterministic offline Terraform HCL baseline preview + provenance (always requires_approval=true; never executes terraform apply).",
        ),
        tool_desc::<EstimatePricingArgs>(
            "p2a_estimate_pricing",
            "Run offline monthly AWS cost estimation returning itemized costs, container totals, and unpriced node IDs.",
        ),
        tool_desc::<RunSimulationArgs>(
            "p2a_run_simulation",
            "Run deterministic bounded discrete-event simulation returning p50/p95/p99 latency metrics and bottleneck node IDs.",
        ),
        tool_desc::<DiscoverPreviewArgs>(
            "p2a_discover_preview",
            "Run read-only cloud/MiniStack/mock discovery preview returning merge summary and requires_approval=true (never overwrites).",
        ),
        tool_desc::<RenderLayoutSummaryArgs>(
            "p2a_render_layout_summary",
            "Compute deterministic compound layout and return bounds, hard/soft quality metrics, and validation summary.",
        ),
    ]
}

fn eca_tools() -> Vec<McpToolDescriptor> {
    vec![
        tool_desc::<ReviewArchitectureArgs>(
            "p2a_review_architecture",
            "Run deterministic 6-pillar AWS Well-Architected & Security/Cost Guardrails review (read-only; emits Unknown when metadata is missing).",
        ),
        tool_desc::<EvaluateGuardrailsArgs>(
            "p2a_evaluate_guardrails",
            "Evaluate strict Security & Cost Guardrails against a stored document and optional monthly USD budget.",
        ),
        tool_desc::<ValidateIacArgs>(
            "p2a_validate_iac",
            "Validate Terraform HCL offline via pure static parser & security checks (blocks provisioners/remote backends/traversal; never runs terraform apply).",
        ),
        tool_desc::<ImportIacPreviewArgs>(
            "p2a_import_iac_preview",
            "Preview importing Terraform HCL or `terraform show -json` state/plan with sensitive-value redaction (always requires_approval=true).",
        ),
        tool_desc::<ImportCloudFormationPreviewArgs>(
            "p2a_import_cloudformation_preview",
            "Preview importing CloudFormation YAML/JSON or synthesized AWS CDK templates (always requires_approval=true).",
        ),
        tool_desc::<CompareSourcesArgs>(
            "p2a_compare_sources",
            "Compare canonical diagram against Terraform/CloudFormation/CDK source returning DriftReport + bidirectional proposals (requires_approval=true).",
        ),
        tool_desc::<ProposeDiagramToIacArgs>(
            "p2a_propose_diagram_to_iac",
            "Propose a Diagram -> IaC HCL patch against an existing IaC source (always requires_approval=true; never writes files directly).",
        ),
        tool_desc::<ProposeIacToDiagramArgs>(
            "p2a_propose_iac_to_diagram",
            "Propose an IaC -> Diagram TopologyPatch preserving user layout pins and stale_candidates (never auto-deletes; requires_approval=true).",
        ),
        tool_desc::<GetDriftReportArgs>(
            "p2a_get_drift_report",
            "Compute a read-only DriftReport between a stored diagram and an external IaC source using stable identity matching.",
        ),
        tool_desc::<PreviewFindingAutofixArgs>(
            "p2a_preview_finding_autofix",
            "Preview a deterministic 1-click Well-Architected Auto-Fix TopologyPatch + Cost Delta + Guardrails (always requires_approval=true; never auto-commits or returns approval secrets).",
        ),
    ]
}

/// Returns the complete versioned catalog of 26 MCP tools exposed by `prompt2aws-mcp`.
pub fn registered_tools() -> Vec<McpToolDescriptor> {
    let mut tools = core_tools();
    tools.extend(workbench_tools());
    tools.extend(eca_tools());
    tools
}
