//! AI assistant & model profile MCP tool argument schemas and descriptors (`MCP-4`).

use schemars::JsonSchema;
use serde::Deserialize;

use super::output_schemas::{AskArchitectureOutput, DistillSpecOutput, ListModelProfilesOutput};
use super::types::{
    build_tool, McpToolAnnotations, RegisteredTool, ToolExecutionPolicy, ToolToolset,
};

/// Read-only architecture Q&A against a stored diagram (`network-read-only`).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AskArchitectureArgs {
    pub document_id: String,
    pub question: String,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub selected_nodes: Vec<String>,
    #[serde(default)]
    pub selected_containers: Vec<String>,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// Optional maximum output tokens (`512..=16_384`; defaults to profile or `2048`).
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    #[serde(default)]
    pub max_context_bytes: Option<usize>,
}

/// Propose an AI-assisted surgical edit (`TopologyPatch` preview persisted for human approval).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposeAiEditArgs {
    pub document_id: String,
    pub prompt: String,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub selected_nodes: Vec<String>,
    #[serde(default)]
    pub selected_containers: Vec<String>,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub max_heal_rounds: Option<u8>,
}

/// List configured session AI model profiles and boolean BYOK readiness (zero secrets).
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListModelProfilesArgs {}

/// Distill a raw specification/PRD into a structured Markdown Architecture Brief (network-read-only).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct DistillSpecArgs {
    pub prompt: String,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

pub(super) fn ai_registered_tools() -> Vec<RegisteredTool> {
    vec![
        build_tool::<AskArchitectureArgs>(
            "p2a_ask_architecture",
            "Answer an architecture question read-only against a stored document using redacted coordinate-free topology context (never mutates workspace or commits patches).",
            vec![ToolToolset::Ai],
            ToolExecutionPolicy::NetworkReadOnly,
            McpToolAnnotations {
                title: "Ask Architecture Question".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: true,
            },
        )
        .with_output_schema::<AskArchitectureOutput>(),
        build_tool::<ProposeAiEditArgs>(
            "p2a_propose_ai_edit",
            "Generate a validated AI TopologyPatch proposal for human approval (preserves manual layout pins; persists pending_approval in SQLite without auto-committing or returning approval secrets).",
            vec![ToolToolset::Ai],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Propose AI Edit".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: true,
            },
        ),
        build_tool::<ListModelProfilesArgs>(
            "p2a_list_model_profiles",
            "List configured AI model profiles and boolean BYOK provider readiness (sanitizes URL userinfo/query/fragment and never returns secrets).",
            vec![ToolToolset::Ai],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "List Model Profiles".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<ListModelProfilesOutput>(),
        build_tool::<DistillSpecArgs>(
            "p2a_distill_spec",
            "Distill a raw specification or large PRD into a concise 6-section Markdown Architecture Brief (network-read-only; redacts secrets; never mutates workspace or commits proposals).",
            vec![ToolToolset::Ai],
            ToolExecutionPolicy::NetworkReadOnly,
            McpToolAnnotations {
                title: "Distill Architecture Specification".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: true,
            },
        )
        .with_output_schema::<DistillSpecOutput>(),
    ]
}
