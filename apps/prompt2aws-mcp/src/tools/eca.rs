//! Executable Cloud Architecture (ECA) Well-Architected, IaC, and Drift MCP tool schemas (`MCP-0`).

use schemars::JsonSchema;
use serde::Deserialize;

use super::output_schemas::{
    CompareWorkspaceDriftOutput, EvaluateGuardrailsOutput, GetDriftReportOutput,
    IacImportPreviewOutput, ListWorkspaceIacFilesOutput, ReviewArchitectureOutput,
    ValidateIacOutput,
};
use super::types::{
    build_tool, McpToolAnnotations, RegisteredTool, ToolExecutionPolicy, ToolToolset,
};

/// 6-pillar AWS Well-Architected & Guardrails review (read-only).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewArchitectureArgs {
    pub document_id: String,
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    #[serde(default)]
    pub include_not_applicable: bool,
    /// Optional waiver IDs resolved strictly from workspace-owner `.prompt2aws/mcp-policy.yaml` (`governance.default_waivers_file`).
    #[serde(default)]
    pub waiver_ids: Option<Vec<String>>,
}

/// Strict Security & Cost Guardrails evaluation (read-only).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct EvaluateGuardrailsArgs {
    pub document_id: String,
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    #[serde(default)]
    pub strict: Option<bool>,
    /// Optional waiver IDs resolved strictly from workspace-owner `.prompt2aws/mcp-policy.yaml` (`governance.default_waivers_file`).
    #[serde(default)]
    pub waiver_ids: Option<Vec<String>>,
}

/// Pure offline HCL static & security validator (never runs terraform apply).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateIacArgs {
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub hcl_content: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
}

/// Preview Terraform HCL or `terraform show -json` import (`requires_approval: true`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportIacPreviewArgs {
    /// `"terraform"` or `"tfjson"`.
    pub source_kind: String,
    #[serde(default)]
    pub source_id: Option<String>,
    pub content: String,
}

/// Preview CloudFormation or synthesized AWS CDK template import (`requires_approval: true`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportCloudFormationPreviewArgs {
    #[serde(default)]
    pub source_id: Option<String>,
    pub template_content: String,
}

/// Compare diagram against external IaC source and return drift + directional proposals.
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

/// Generate approval-gated Diagram -> IaC patch proposal.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposeDiagramToIacArgs {
    pub document_id: String,
    pub source_kind: String,
    #[serde(default)]
    pub source_id: Option<String>,
    pub content: String,
}

/// Generate approval-gated IaC -> Diagram TopologyPatch proposal (preserves pins & stale candidates).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposeIacToDiagramArgs {
    pub document_id: String,
    pub source_kind: String,
    #[serde(default)]
    pub source_id: Option<String>,
    pub content: String,
}

/// Compute read-only DriftReport between canonical diagram and an IaC source.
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

/// Preview a deterministic 1-click Well-Architected Auto-Fix (`requires_approval: true`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PreviewFindingAutofixArgs {
    pub document_id: String,
    pub finding_id: String,
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
}

/// List bounded workspace-relative IaC files (`MCP-5`, read-only).
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListWorkspaceIacFilesArgs {}

/// Compare a document against a workspace IaC file and persist an approval-gated `drift_sync_proposal` (`MCP-5`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareWorkspaceDriftArgs {
    pub document_id: String,
    pub rel_path: String,
    #[serde(default)]
    pub source_kind: Option<String>,
    /// Optional direction: `iac_to_diagram | diagram_to_iac`.
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub target_rel_path: Option<String>,
    #[serde(default)]
    pub policy: Option<String>,
}

pub(super) fn eca_registered_tools() -> Vec<RegisteredTool> {
    vec![
        build_tool::<ReviewArchitectureArgs>(
            "p2a_review_architecture",
            "Run deterministic 6-pillar AWS Well-Architected & Security/Cost Guardrails review (read-only; emits Unknown when metadata is missing).",
            vec![ToolToolset::Eca],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Review Architecture".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<ReviewArchitectureOutput>(),
        build_tool::<EvaluateGuardrailsArgs>(
            "p2a_evaluate_guardrails",
            "Evaluate strict Security & Cost Guardrails against a stored document and optional monthly USD budget.",
            vec![ToolToolset::Eca],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Evaluate Guardrails".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<EvaluateGuardrailsOutput>(),
        build_tool::<ValidateIacArgs>(
            "p2a_validate_iac",
            "Validate Terraform HCL offline via pure static parser & security checks (blocks provisioners/remote backends/traversal; never runs terraform apply).",
            vec![ToolToolset::Eca],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Validate IaC Offline".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<ValidateIacOutput>(),
        build_tool::<ImportIacPreviewArgs>(
            "p2a_import_iac_preview",
            "Preview importing Terraform HCL or `terraform show -json` state/plan with sensitive-value redaction and durable pending_approval proposal persistence (always requires_approval=true).",
            vec![ToolToolset::Eca],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Import IaC Preview".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        )
        .with_output_schema::<IacImportPreviewOutput>(),
        build_tool::<ImportCloudFormationPreviewArgs>(
            "p2a_import_cloudformation_preview",
            "Preview importing CloudFormation YAML/JSON or synthesized AWS CDK templates and persist durable pending_approval proposal (always requires_approval=true).",
            vec![ToolToolset::Eca],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Import CloudFormation Preview".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        )
        .with_output_schema::<IacImportPreviewOutput>(),
        build_tool::<CompareSourcesArgs>(
            "p2a_compare_sources",
            "Compare canonical diagram against Terraform/CloudFormation/CDK source returning DriftReport + durable proposal when patch operations are proposed (requires_approval=true).",
            vec![ToolToolset::Eca],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Compare Diagram & IaC Sources".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        ),
        build_tool::<ProposeDiagramToIacArgs>(
            "p2a_propose_diagram_to_iac",
            "Propose a Diagram -> IaC HCL patch against an existing IaC source (always requires_approval=true; never writes files directly).",
            vec![ToolToolset::Eca],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Propose Diagram to IaC".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        ),
        build_tool::<ProposeIacToDiagramArgs>(
            "p2a_propose_iac_to_diagram",
            "Propose an IaC -> Diagram TopologyPatch preserving user layout pins and stale_candidates (never auto-deletes; requires_approval=true).",
            vec![ToolToolset::Eca],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Propose IaC to Diagram".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        ),
        build_tool::<GetDriftReportArgs>(
            "p2a_get_drift_report",
            "Compute a read-only DriftReport between a stored diagram and an external IaC source using stable identity matching.",
            vec![ToolToolset::Eca],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Get Drift Report".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<GetDriftReportOutput>(),
        build_tool::<PreviewFindingAutofixArgs>(
            "p2a_preview_finding_autofix",
            "Preview a deterministic 1-click Well-Architected Auto-Fix TopologyPatch + Cost Delta + Guardrails (always requires_approval=true; never auto-commits or returns approval secrets).",
            vec![ToolToolset::Eca],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Preview Finding Auto-Fix".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        ),
        build_tool::<ListWorkspaceIacFilesArgs>(
            "p2a_list_workspace_iac_files",
            "List bounded workspace-relative Terraform/CloudFormation/CDK files inside the allowlisted workspace (max 200 files, max depth 6, read-only).",
            vec![ToolToolset::Eca],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "List Workspace IaC Files".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<ListWorkspaceIacFilesOutput>(),
        build_tool::<CompareWorkspaceDriftArgs>(
            "p2a_compare_workspace_drift",
            "Compare a document against a workspace IaC file and persist an approval-gated drift_sync_proposal (never auto-applies or exposes approval tokens).",
            vec![ToolToolset::Eca],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Compare Workspace Drift".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        )
        .with_output_schema::<CompareWorkspaceDriftOutput>(),
    ]
}
