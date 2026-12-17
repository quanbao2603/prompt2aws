//! Executable Cloud Architecture (ECA) Well-Architected, IaC, and Drift MCP tools (`MCP-0`, `S3-5`).

pub use super::eca_args::{
    CompareSourcesArgs, CompareWorkspaceDriftArgs, EvaluateGuardrailsArgs, GetDriftReportArgs,
    ImportCloudFormationPreviewArgs, ImportIacPreviewArgs, ListWorkspaceIacFilesArgs,
    PreviewFindingAutofixArgs, ProposeDiagramToIacArgs, ProposeIacToDiagramArgs,
    ReviewArchitectureArgs, ReviewAwsLiveArgs, ValidateIacArgs,
};
use super::output_schemas::{
    CompareSourcesOutput, CompareWorkspaceDriftOutput, EvaluateGuardrailsOutput,
    GetDriftReportOutput, IacImportPreviewOutput, ListWorkspaceIacFilesOutput,
    PreviewFindingAutofixOutput, ProposeDiagramToIacOutput, ProposeIacToDiagramOutput,
    ReviewArchitectureOutput, ReviewAwsLiveOutput, ValidateIacOutput,
};
use super::profiles::ToolProfile;
use super::types::{
    build_tool, ActionScope, McpToolAnnotationsSpec, McpToolEntry, McpToolHandlerFn,
    RegisteredTool, ToolExecutionPolicy, ToolToolset,
};
use crate::handlers::{analysis, analysis_proposal, iac_sim, workspace_drift};
use crate::protocol::mcp_apps::UI_URI_PROPOSAL_DIFF;
use crate::protocol::tool_router::ToolReplyPayload;

pub(crate) const ECA_TOOL_ENTRIES: &[McpToolEntry] = &[
    build_tool::<ReviewArchitectureArgs>(
        "p2a_review_architecture",
        "Run deterministic 6-pillar AWS Well-Architected & Security/Cost Guardrails review (read-only; emits Unknown when metadata is missing).",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Review Architecture",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            analysis::review_architecture(c.architecture_review_deps(), args)
        }),
    )
    .with_output_schema::<ReviewArchitectureOutput>()
    .with_profiles(&[ToolProfile::Reviewer, ToolProfile::Architect]),
    build_tool::<ReviewAwsLiveArgs>(
        "p2a_review_aws_live",
        "Read official AWS Security Hub, Config, and Well-Architected Tool observations and reconcile them with a stored architecture document; never mutates AWS or workspace state.",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::NetworkReadOnly,
        McpToolAnnotationsSpec {
            title: "Review Live AWS Governance",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: true,
        },
        McpToolHandlerFn::Async(|call| {
            Box::pin(async move {
                let (c, args) = call.split()?;
                analysis::review_aws_live(c.architecture_review_deps(), args)
                    .await
                    .map(ToolReplyPayload::Json)
            })
        }),
    )
    .with_output_schema::<ReviewAwsLiveOutput>()
    .with_profiles(&[ToolProfile::Reviewer, ToolProfile::Architect])
    .with_scopes(&[ActionScope::NetworkRead]),
    build_tool::<EvaluateGuardrailsArgs>(
        "p2a_evaluate_guardrails",
        "Evaluate strict Security & Cost Guardrails against a stored document and optional monthly USD budget.",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Evaluate Guardrails",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            analysis::evaluate_guardrails(c.architecture_review_deps(), args)
        }),
    )
    .with_output_schema::<EvaluateGuardrailsOutput>()
    .with_profiles(&[ToolProfile::Reviewer]),
    build_tool::<ValidateIacArgs>(
        "p2a_validate_iac",
        "Validate Terraform HCL offline via pure static parser & security checks (blocks provisioners/remote backends/traversal; never runs terraform apply).",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Validate IaC Offline",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            iac_sim::validate_iac(&c.queries(), &c.governance(), args)
        }),
    )
    .with_output_schema::<ValidateIacOutput>()
    .with_profiles(&[ToolProfile::Iac]),
    build_tool::<ImportIacPreviewArgs>(
        "p2a_import_iac_preview",
        "Preview importing Terraform HCL or `terraform show -json` state/plan with sensitive-value redaction and durable pending_approval proposal persistence (always requires_approval=true).",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Import IaC Preview",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            iac_sim::import_iac_preview(c.iac_import_deps(), args)
        }),
    )
    .with_output_schema::<IacImportPreviewOutput>()
    .with_profiles(&[ToolProfile::Iac])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<ImportCloudFormationPreviewArgs>(
        "p2a_import_cloudformation_preview",
        "Preview importing CloudFormation YAML/JSON or synthesized AWS CDK templates and persist durable pending_approval proposal (always requires_approval=true).",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Import CloudFormation Preview",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            iac_sim::import_cfn_preview(c.iac_import_deps(), args)
        }),
    )
    .with_output_schema::<IacImportPreviewOutput>()
    .with_profiles(&[ToolProfile::Iac])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<CompareSourcesArgs>(
        "p2a_compare_sources",
        "Compare canonical diagram against Terraform/CloudFormation/CDK source returning DriftReport + durable proposal when patch operations are proposed (requires_approval=true).",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Compare Diagram & IaC Sources",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            analysis_proposal::compare_sources(c.governance_proposal_deps(), args)
        }),
    )
    .with_output_schema::<CompareSourcesOutput>()
    .with_profiles(&[ToolProfile::Iac])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<ProposeDiagramToIacArgs>(
        "p2a_propose_diagram_to_iac",
        "Propose a Diagram -> IaC HCL patch against an existing IaC source (always requires_approval=true; never writes files directly).",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Propose Diagram to IaC",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            workspace_drift::propose_diagram_to_iac(c.governance_proposal_deps(), args)
        }),
    )
    .with_output_schema::<ProposeDiagramToIacOutput>()
    .with_profiles(&[ToolProfile::Iac])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<ProposeIacToDiagramArgs>(
        "p2a_propose_iac_to_diagram",
        "Propose an IaC -> Diagram TopologyPatch preserving user layout pins and stale_candidates (never auto-deletes; requires_approval=true).",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Propose IaC to Diagram",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            workspace_drift::propose_iac_to_diagram(c.governance_proposal_deps(), args)
        }),
    )
    .with_output_schema::<ProposeIacToDiagramOutput>()
    .with_profiles(&[ToolProfile::Iac])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<GetDriftReportArgs>(
        "p2a_get_drift_report",
        "Compute a read-only DriftReport between a stored diagram and an external IaC source using stable identity matching.",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Get Drift Report",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            analysis_proposal::get_drift_report(&c.queries(), &c.governance(), args)
        }),
    )
    .with_output_schema::<GetDriftReportOutput>()
    .with_profiles(&[ToolProfile::Reviewer, ToolProfile::Iac]),
    build_tool::<PreviewFindingAutofixArgs>(
        "p2a_preview_finding_autofix",
        "Preview a deterministic 1-click Well-Architected Auto-Fix TopologyPatch + Cost Delta + Guardrails (always requires_approval=true; never auto-commits or returns approval secrets).",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Preview Finding Auto-Fix",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            analysis_proposal::preview_finding_autofix(c.governance_proposal_deps(), args, c.cancel)
        }),
    )
    .with_output_schema::<PreviewFindingAutofixOutput>()
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<ListWorkspaceIacFilesArgs>(
        "p2a_list_workspace_iac_files",
        "List bounded workspace-relative Terraform/CloudFormation/CDK files inside the allowlisted workspace (max 200 files, max depth 6, read-only).",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "List Workspace IaC Files",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            workspace_drift::list_workspace_iac_files(&c.governance(), args)
        }),
    )
    .with_output_schema::<ListWorkspaceIacFilesOutput>()
    .with_profiles(&[ToolProfile::Iac]),
    build_tool::<CompareWorkspaceDriftArgs>(
        "p2a_compare_workspace_drift",
        "Compare a document against a workspace IaC file and persist an approval-gated drift_sync_proposal (never auto-applies or exposes approval tokens).",
        &[ToolToolset::Eca],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Compare Workspace Drift",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            workspace_drift::compare_workspace_drift(
                &c.governance(),
                c.ctx.policy(),
                c.ctx.nonce_source(),
                c.ctx.actor(),
                args,
            )
        }),
    )
    .with_output_schema::<CompareWorkspaceDriftOutput>()
    .with_profiles(&[ToolProfile::Iac])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
];

pub(super) fn eca_registered_tools() -> Vec<RegisteredTool> {
    ECA_TOOL_ENTRIES
        .iter()
        .map(McpToolEntry::to_registered_tool)
        .collect()
}
