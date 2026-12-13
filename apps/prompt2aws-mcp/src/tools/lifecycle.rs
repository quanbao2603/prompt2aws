//! Lifecycle & audit MCP tool argument schemas and descriptors (`MCP-3` / `MCP-5`).

use schemars::JsonSchema;
use serde::Deserialize;

use super::output_schemas::{
    ListAuditEventsOutput, ListProposalsOutput, RequestDeleteDocumentOutput,
};
use super::types::{
    build_tool, McpToolAnnotations, RegisteredTool, ToolExecutionPolicy, ToolToolset,
};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListProposalsArgs {
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub kinds: Option<Vec<String>>,
    #[serde(default)]
    pub statuses: Option<Vec<String>>,
    #[serde(default)]
    pub include_terminal: bool,
    #[serde(default)]
    pub include_receipts: bool,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetProposalArgs {
    pub proposal_id: String,
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    /// Element section to inspect: `summary | containers | nodes | edges | annotations` (default `summary`).
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RequestDeleteDocumentArgs {
    pub document_id: String,
    pub expected_document_revision: u64,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListAuditEventsArgs {
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

pub(super) fn lifecycle_registered_tools() -> Vec<RegisteredTool> {
    vec![
        build_tool::<ListProposalsArgs>(
            "p2a_list_proposals",
            "List workspace or document proposals across all 5 kinds with optional terminal receipts and cursor pagination (read-only).",
            vec![ToolToolset::Lifecycle],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "List Proposals".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<ListProposalsOutput>(),
        build_tool::<GetProposalArgs>(
            "p2a_get_proposal",
            "Inspect a proposal or terminal receipt without calling AI providers; supports section/cursor pagination for large candidates and strips approval secrets/layouts (read-only).",
            vec![ToolToolset::Lifecycle],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Get Proposal".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        ),
        build_tool::<RequestDeleteDocumentArgs>(
            "p2a_request_delete_document",
            "Request deletion of a document (persists pending_approval mcp_delete_request in SQLite for human approval via Web UI or CLI; never returns approval secret or auto-deletes).",
            vec![ToolToolset::Lifecycle],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Request Delete Document".to_string(),
                read_only_hint: false,
                destructive_hint: true,
                idempotent_hint: false,
                open_world_hint: false,
            },
        )
        .with_output_schema::<RequestDeleteDocumentOutput>(),
        build_tool::<ListAuditEventsArgs>(
            "p2a_list_audit_events",
            "List whitelisted and redacted workspace audit events with optional document filter (strips token nonces and signatures, read-only).",
            vec![ToolToolset::Lifecycle],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "List Audit Events".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<ListAuditEventsOutput>(),
    ]
}
