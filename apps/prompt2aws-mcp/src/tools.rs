//! MCP tool definitions with JSON Schemas auto-generated from Rust types via `schemars`.
//!
//! Exposes 24 versioned tools (`x-p2a-schema-version = 1`): 9 core document/patch/export tools,
//! 6 Sprint 3 Workbench & Creation tools (`T3.1`), and 9 Executable Cloud Architecture (`ECA-7`)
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
    /// Target: `mock | ministack`.
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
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

fn schema_value<T: JsonSchema>() -> Value {
    serde_json::to_value(schema_for!(T)).unwrap_or_else(|_| serde_json::json!({ "type": "object" }))
}

/// Returns the complete versioned catalog of 24 MCP tools exposed by `prompt2aws-mcp`.
pub fn registered_tools() -> Vec<McpToolDescriptor> {
    vec![
        McpToolDescriptor {
            name: "p2a_list_documents".to_string(),
            description: "List architecture documents stored in the local SQLite workspace (read-only).".to_string(),
            input_schema: schema_value::<ListDocumentsArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_get_topology".to_string(),
            description: "Read semantic topology and topology_fingerprint for a document (strips layout_overrides and raw XML).".to_string(),
            input_schema: schema_value::<GetTopologyArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_search_catalog".to_string(),
            description: "Search AWS Architecture Icons catalog by service alias, acronym, or slug.".to_string(),
            input_schema: schema_value::<SearchCatalogArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_validate_architecture".to_string(),
            description: "Run 4-layer p2a-validator (schema, catalog, AWS scope, best practices) on a document.".to_string(),
            input_schema: schema_value::<ValidateArchitectureArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_propose_topology_patch".to_string(),
            description: "Validate and preview a semantic TopologyPatch via wire firewall + Edit Gate (persists pending proposal in SQLite; never auto-commits).".to_string(),
            input_schema: schema_value::<ProposeTopologyPatchArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_commit_proposal".to_string(),
            description: "Commit a validated proposal (survives MCP restarts); requires a one-time semantically-bound approval token.".to_string(),
            input_schema: schema_value::<CommitProposalArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_export_architecture".to_string(),
            description: "Export a validated document to SVG/PNG/Draw.io/Mermaid inside the allowlisted workspace.".to_string(),
            input_schema: schema_value::<ExportArchitectureArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_list_versions".to_string(),
            description: "List immutable version history snapshots for a document (read-only).".to_string(),
            input_schema: schema_value::<ListVersionsArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_request_restore_version".to_string(),
            description: "Request restoring a historical snapshot (returns requires_approval + one-time token unless approved).".to_string(),
            input_schema: schema_value::<RequestRestoreVersionArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_create_document".to_string(),
            description: "Create a new blank or Golden AWS sample architecture document in the local SQLite workspace.".to_string(),
            input_schema: schema_value::<CreateDocumentArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_generate_terraform".to_string(),
            description: "Generate deterministic offline Terraform HCL baseline preview + provenance (always requires_approval=true; never executes terraform apply).".to_string(),
            input_schema: schema_value::<GenerateTerraformArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_estimate_pricing".to_string(),
            description: "Run offline monthly AWS cost estimation returning itemized costs, container totals, and unpriced node IDs.".to_string(),
            input_schema: schema_value::<EstimatePricingArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_run_simulation".to_string(),
            description: "Run deterministic bounded discrete-event simulation returning p50/p95/p99 latency metrics and bottleneck node IDs.".to_string(),
            input_schema: schema_value::<RunSimulationArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_discover_preview".to_string(),
            description: "Run read-only cloud/MiniStack/mock discovery preview returning merge summary and requires_approval=true (never overwrites).".to_string(),
            input_schema: schema_value::<DiscoverPreviewArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_render_layout_summary".to_string(),
            description: "Compute deterministic compound layout and return bounds, hard/soft quality metrics, and validation summary.".to_string(),
            input_schema: schema_value::<RenderLayoutSummaryArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_review_architecture".to_string(),
            description: "Run deterministic 6-pillar AWS Well-Architected & Security/Cost Guardrails review (read-only; emits Unknown when metadata is missing).".to_string(),
            input_schema: schema_value::<ReviewArchitectureArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_evaluate_guardrails".to_string(),
            description: "Evaluate strict Security & Cost Guardrails against a stored document and optional monthly USD budget.".to_string(),
            input_schema: schema_value::<EvaluateGuardrailsArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_validate_iac".to_string(),
            description: "Validate Terraform HCL offline via pure static parser & security checks (blocks provisioners/remote backends/traversal; never runs terraform apply).".to_string(),
            input_schema: schema_value::<ValidateIacArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_import_iac_preview".to_string(),
            description: "Preview importing Terraform HCL or `terraform show -json` state/plan with sensitive-value redaction (always requires_approval=true).".to_string(),
            input_schema: schema_value::<ImportIacPreviewArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_import_cloudformation_preview".to_string(),
            description: "Preview importing CloudFormation YAML/JSON or synthesized AWS CDK templates (always requires_approval=true).".to_string(),
            input_schema: schema_value::<ImportCloudFormationPreviewArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_compare_sources".to_string(),
            description: "Compare canonical diagram against Terraform/CloudFormation/CDK source returning DriftReport + bidirectional proposals (requires_approval=true).".to_string(),
            input_schema: schema_value::<CompareSourcesArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_propose_diagram_to_iac".to_string(),
            description: "Propose a Diagram -> IaC HCL patch against an existing IaC source (always requires_approval=true; never writes files directly).".to_string(),
            input_schema: schema_value::<ProposeDiagramToIacArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_propose_iac_to_diagram".to_string(),
            description: "Propose an IaC -> Diagram TopologyPatch preserving user layout pins and stale_candidates (never auto-deletes; requires_approval=true).".to_string(),
            input_schema: schema_value::<ProposeIacToDiagramArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
        McpToolDescriptor {
            name: "p2a_get_drift_report".to_string(),
            description: "Compute a read-only DriftReport between a stored diagram and an external IaC source using stable identity matching.".to_string(),
            input_schema: schema_value::<GetDriftReportArgs>(),
            schema_version: MCP_TOOL_SCHEMA_VERSION,
        },
    ]
}
