//! Typed argument schemas for Executable Cloud Architecture (ECA) MCP tools (`MCP-0`).

use schemars::JsonSchema;
use serde::Deserialize;

use super::super::enums::{
    CompareSourceKindArg, DriftDirectionArg, DriftPolicyArg, IacSourceKindArg,
};

/// 6-pillar AWS Well-Architected & Guardrails review (read-only).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewArchitectureArgs {
    /// Live architecture document ID (mutually exclusive with `proposal_id`).
    #[serde(default)]
    pub document_id: Option<String>,
    /// Optional pending/approved proposal ID to review candidate document read-only (mutually exclusive with `document_id`).
    #[serde(default)]
    pub proposal_id: Option<String>,
    /// Optional monthly USD budget threshold (tightened fail-closed against workspace policy ceiling).
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    /// Include `NotApplicable` rules in findings output.
    #[serde(default)]
    pub include_not_applicable: bool,
    /// Optional waiver IDs resolved strictly from workspace-owner `.prompt2aws/mcp-policy.yaml` (`governance.default_waivers_file`).
    #[serde(default)]
    pub waiver_ids: Option<Vec<String>>,
}

/// Read-only official AWS governance scan reconciled with a stored architecture document.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewAwsLiveArgs {
    pub document_id: String,
    #[serde(default = "default_live_region")]
    pub region: String,
    #[serde(default)]
    pub profile: Option<String>,
    /// Optional source names: `securityhub`, `config`, and `wa_tool`.
    #[serde(default)]
    pub sources: Option<Vec<String>>,
    #[serde(default)]
    pub wa_workload_id: Option<String>,
    #[serde(default)]
    pub wa_lens: Option<String>,
    #[serde(default)]
    pub max_findings: Option<usize>,
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    #[serde(default)]
    pub include_not_applicable: bool,
    #[serde(default)]
    pub waiver_ids: Option<Vec<String>>,
}

fn default_live_region() -> String {
    "us-east-1".to_string()
}

/// Strict Security & Cost Guardrails evaluation (read-only).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct EvaluateGuardrailsArgs {
    /// Live architecture document ID (mutually exclusive with `proposal_id`).
    #[serde(default)]
    pub document_id: Option<String>,
    /// Optional pending/approved proposal ID to evaluate candidate document read-only (mutually exclusive with `document_id`).
    #[serde(default)]
    pub proposal_id: Option<String>,
    /// Optional monthly USD budget threshold (tightened fail-closed against workspace policy ceiling).
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    /// Enforce strict High/Critical guardrail blocking (cannot relax stricter workspace policy).
    #[serde(default)]
    pub strict: Option<bool>,
    /// Optional waiver IDs resolved strictly from workspace-owner `.prompt2aws/mcp-policy.yaml` (`governance.default_waivers_file`).
    #[serde(default)]
    pub waiver_ids: Option<Vec<String>>,
}

/// Pure offline HCL static & security validator (never runs terraform apply).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateIacArgs {
    /// Live architecture document ID to generate and validate Terraform HCL from (mutually exclusive with `hcl_content`).
    #[serde(default)]
    pub document_id: Option<String>,
    /// Raw Terraform HCL string to validate statically (mutually exclusive with `document_id`).
    #[serde(default)]
    pub hcl_content: Option<String>,
    /// Optional page ID scope when validating via `document_id`.
    #[serde(default)]
    pub page_id: Option<String>,
}

/// Preview Terraform HCL or `terraform show -json` import (`requires_approval: true`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportIacPreviewArgs {
    /// External IaC format (`terraform` or `tfjson`).
    pub source_kind: IacSourceKindArg,
    /// Optional logical source identifier/filename label.
    #[serde(default)]
    pub source_id: Option<String>,
    /// Terraform HCL or `terraform show -json` payload (bounded <= 2 MiB).
    pub content: String,
}

/// Preview CloudFormation or synthesized AWS CDK template import (`requires_approval: true`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportCloudFormationPreviewArgs {
    /// Optional logical source identifier/filename label.
    #[serde(default)]
    pub source_id: Option<String>,
    /// CloudFormation YAML/JSON or synthesized CDK template payload.
    pub template_content: String,
}

/// Compare diagram against external IaC source and return drift + directional proposals.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareSourcesArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// External IaC source format.
    pub source_kind: CompareSourceKindArg,
    /// Optional logical source identifier/filename label.
    #[serde(default)]
    pub source_id: Option<String>,
    /// External IaC source content.
    pub content: String,
    /// Source-of-truth conflict resolution policy (default `manual_approval_merge`).
    #[serde(default)]
    pub policy: Option<DriftPolicyArg>,
}

/// Generate approval-gated Diagram -> IaC patch proposal.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposeDiagramToIacArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// External IaC source format (only `terraform` is supported for HCL patch generation).
    pub source_kind: CompareSourceKindArg,
    /// Optional workspace-relative target HCL file path (default `main.tf`).
    #[serde(default)]
    pub source_id: Option<String>,
    /// Existing Terraform HCL source content.
    pub content: String,
}

/// Generate approval-gated IaC -> Diagram TopologyPatch proposal (preserves pins & stale candidates).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposeIacToDiagramArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// External IaC source format.
    pub source_kind: CompareSourceKindArg,
    /// Optional logical source identifier/filename label.
    #[serde(default)]
    pub source_id: Option<String>,
    /// External IaC source content.
    pub content: String,
}

/// Compute read-only DriftReport between canonical diagram and an IaC source.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetDriftReportArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// External IaC source format.
    pub source_kind: CompareSourceKindArg,
    /// Optional logical source identifier/filename label.
    #[serde(default)]
    pub source_id: Option<String>,
    /// External IaC source content.
    pub content: String,
    /// Source-of-truth conflict resolution policy (default `manual_approval_merge`).
    #[serde(default)]
    pub policy: Option<DriftPolicyArg>,
}

/// Preview a deterministic 1-click Well-Architected Auto-Fix (`requires_approval: true`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PreviewFindingAutofixArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Well-Architected `finding_id` from `p2a_review_architecture` / `p2a_evaluate_guardrails`.
    pub finding_id: String,
    /// Optional monthly USD budget threshold (tightened against workspace policy ceiling).
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
}

/// List bounded workspace-relative IaC files (`MCP-5`, read-only).
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListWorkspaceIacFilesArgs {}

/// Compare a document against a workspace IaC file and persist an approval-gated `drift_sync_proposal` (`MCP-5`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareWorkspaceDriftArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Workspace-relative IaC file path inside the allowlisted workspace.
    pub rel_path: String,
    /// Optional explicit IaC source format (auto-detected from extension if omitted).
    #[serde(default)]
    pub source_kind: Option<CompareSourceKindArg>,
    /// Optional directional sync filter (`iac_to_diagram` or `diagram_to_iac`).
    #[serde(default)]
    pub direction: Option<DriftDirectionArg>,
    /// Optional workspace-relative destination path for `diagram_to_iac`.
    #[serde(default)]
    pub target_rel_path: Option<String>,
    /// Source-of-truth conflict resolution policy.
    #[serde(default)]
    pub policy: Option<DriftPolicyArg>,
}
