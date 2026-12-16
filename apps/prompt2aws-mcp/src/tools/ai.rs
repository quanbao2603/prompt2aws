//! AI assistant & model profile MCP tool argument schemas and descriptors (`MCP-4`, `S3-5`).

use schemars::JsonSchema;
use serde::Deserialize;

use super::output_schemas::{
    AskArchitectureOutput, DistillSpecOutput, ListModelProfilesOutput, ProposeAiEditOutput,
};
use super::profiles::ToolProfile;
use super::types::{
    build_tool, ActionScope, McpToolAnnotationsSpec, McpToolEntry, McpToolHandlerFn,
    RegisteredTool, ToolExecutionPolicy, ToolToolset,
};
use crate::handlers::{ai_generate, ai_workbench};
use crate::protocol::mcp_apps::UI_URI_PROPOSAL_DIFF;
use crate::protocol::tool_router::ToolReplyPayload;

/// Read-only architecture Q&A against a stored diagram (`network-read-only`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AskArchitectureArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Natural-language architecture question (redacted before provider egress).
    pub question: String,
    /// Optional page ID scope (defaults to the first page).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Optional selected node IDs for focused Q&A context.
    #[serde(default)]
    pub selected_nodes: Vec<String>,
    /// Optional selected container IDs for focused Q&A context.
    #[serde(default)]
    pub selected_containers: Vec<String>,
    /// Optional saved model profile ID override.
    #[serde(default)]
    pub model_profile_id: Option<String>,
    /// Optional AI provider preset override.
    #[serde(default)]
    pub provider: Option<String>,
    /// Optional provider-specific model ID override.
    #[serde(default)]
    pub model: Option<String>,
    /// Optional maximum output tokens (`512..=16_384`; defaults to profile or `2048`).
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    /// Optional maximum serialized topology context budget in bytes.
    #[serde(default)]
    pub max_context_bytes: Option<usize>,
}

/// Propose an AI-assisted surgical edit (`TopologyPatch` preview persisted for human approval).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposeAiEditArgs {
    /// Target architecture document ID.
    pub document_id: String,
    /// Requested semantic topology change in natural language.
    pub prompt: String,
    /// Optional page ID scope (defaults to the first page).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Optional selected node IDs to focus the edit.
    #[serde(default)]
    pub selected_nodes: Vec<String>,
    /// Optional selected container IDs to focus the edit.
    #[serde(default)]
    pub selected_containers: Vec<String>,
    /// Optional saved model profile ID override.
    #[serde(default)]
    pub model_profile_id: Option<String>,
    /// Optional AI provider preset override.
    #[serde(default)]
    pub provider: Option<String>,
    /// Optional provider-specific model ID override.
    #[serde(default)]
    pub model: Option<String>,
    /// Optional bounded self-healing retries (`1..=3`).
    #[serde(default)]
    pub max_heal_rounds: Option<u8>,
}

/// List configured session AI model profiles and boolean BYOK readiness (zero secrets).
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListModelProfilesArgs {}

/// Distill a raw specification/PRD into a structured Markdown Architecture Brief (network-read-only).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct DistillSpecArgs {
    /// Raw architecture specification or PRD text to distill.
    pub prompt: String,
    /// Optional saved model profile ID override.
    #[serde(default)]
    pub model_profile_id: Option<String>,
    /// Optional AI provider preset override.
    #[serde(default)]
    pub provider: Option<String>,
    /// Optional provider-specific model ID override.
    #[serde(default)]
    pub model: Option<String>,
}

pub(crate) const AI_TOOL_ENTRIES: &[McpToolEntry] = &[
    build_tool::<AskArchitectureArgs>(
        "p2a_ask_architecture",
        "Answer an architecture question read-only against a stored document using redacted coordinate-free topology context (never mutates workspace or commits patches).",
        &[ToolToolset::Ai],
        ToolExecutionPolicy::NetworkReadOnly,
        McpToolAnnotationsSpec {
            title: "Ask Architecture Question",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: true,
        },
        McpToolHandlerFn::Async(|call| {
            Box::pin(async move {
                let (c, args) = call.split()?;
                ai_workbench::ask_architecture(
                    &c.queries(),
                    &c.ai_architect(),
                    c.ctx.actor(),
                    args,
                    c.cancel.as_check(),
                    c.progress,
                )
                .await
                .map(ToolReplyPayload::Json)
            })
        }),
    )
    .with_output_schema::<AskArchitectureOutput>()
    .with_profiles(&[ToolProfile::Architect]),
    build_tool::<ProposeAiEditArgs>(
        "p2a_propose_ai_edit",
        "Generate a validated AI TopologyPatch proposal for human approval (preserves manual layout pins; persists pending_approval proposal without auto-committing or returning approval secrets).",
        &[ToolToolset::Ai],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Propose AI Edit",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: true,
        },
        McpToolHandlerFn::Async(|call| {
            Box::pin(async move {
                let (c, args) = call.split()?;
                ai_workbench::propose_ai_edit(
                    c.propose_ai_edit_deps(),
                    args,
                    c.cancel.as_check(),
                    c.progress,
                )
                .await
                .map(ToolReplyPayload::Json)
            })
        }),
    )
    .with_output_schema::<ProposeAiEditOutput>()
    .with_profiles(&[ToolProfile::Architect])
    .with_scopes(&[
        ActionScope::WorkspaceWrite,
        ActionScope::NetworkRead,
        ActionScope::ApprovalRequired,
    ])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<ListModelProfilesArgs>(
        "p2a_list_model_profiles",
        "List configured AI model profiles and boolean BYOK provider readiness (sanitizes URL userinfo/query/fragment and never returns secrets).",
        &[ToolToolset::Ai],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "List Model Profiles",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            ai_workbench::list_model_profiles(&c.auth_model(), args)
        }),
    )
    .with_output_schema::<ListModelProfilesOutput>(),
    build_tool::<DistillSpecArgs>(
        "p2a_distill_spec",
        "Distill a raw specification or large PRD into a concise 6-section Markdown Architecture Brief (network-read-only; redacts secrets; never mutates workspace or commits proposals).",
        &[ToolToolset::Ai],
        ToolExecutionPolicy::NetworkReadOnly,
        McpToolAnnotationsSpec {
            title: "Distill Architecture Specification",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: true,
        },
        McpToolHandlerFn::Async(|call| {
            Box::pin(async move {
                let (c, args) = call.split()?;
                ai_generate::distill_spec(
                    &c.ai_architect(),
                    c.ctx.actor(),
                    args,
                    c.cancel.as_check(),
                    c.progress,
                )
                .await
                .map(ToolReplyPayload::Json)
            })
        }),
    )
    .with_output_schema::<DistillSpecOutput>()
    .with_profiles(&[ToolProfile::Architect]),
];

pub(super) fn ai_registered_tools() -> Vec<RegisteredTool> {
    AI_TOOL_ENTRIES
        .iter()
        .map(McpToolEntry::to_registered_tool)
        .collect()
}
