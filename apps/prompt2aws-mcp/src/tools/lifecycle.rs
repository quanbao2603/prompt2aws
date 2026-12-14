//! Lifecycle & audit MCP tool argument schemas and descriptors (`MCP-3` / `MCP-5`).

use schemars::JsonSchema;
use serde::Deserialize;

use super::enums::{ProposalKindFilterArg, ProposalStatusFilterArg, TopologySectionArg};
use super::output_schemas::{
    GetProposalOutput, ListAuditEventsOutput, ListProposalsOutput, RequestDeleteDocumentOutput,
};
use super::types::{
    build_tool, McpToolAnnotations, RegisteredTool, ToolExecutionPolicy, ToolToolset,
};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListProposalsArgs {
    /// Optional document ID filter.
    #[serde(default)]
    pub document_id: Option<String>,
    /// Optional proposal kind filter list.
    #[serde(default)]
    pub kinds: Option<Vec<ProposalKindFilterArg>>,
    /// Optional proposal lifecycle status filter list.
    #[serde(default)]
    pub statuses: Option<Vec<ProposalStatusFilterArg>>,
    /// Include terminal (`committed`, `applied`, `rejected`, `expired`, `deleted`) proposals.
    #[serde(default)]
    pub include_terminal: bool,
    /// Include terminal audit receipt metadata when available.
    #[serde(default)]
    pub include_receipts: bool,
    /// Maximum proposals per page (`1..=200`, default `50`).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Opaque pagination cursor from a previous `p2a_list_proposals` call.
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetProposalArgs {
    /// Proposal ID to inspect.
    pub proposal_id: String,
    /// Optional owning document ID assertion.
    #[serde(default)]
    pub document_id: Option<String>,
    /// Optional page ID within candidate document (defaults to first page).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Element section to inspect (defaults to `summary`).
    #[serde(default)]
    pub section: Option<TopologySectionArg>,
    /// Opaque section pagination cursor.
    #[serde(default)]
    pub cursor: Option<String>,
    /// Maximum section items per page (`1..=250`, default `100`).
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RequestDeleteDocumentArgs {
    /// Target document ID to delete (pending human approval).
    pub document_id: String,
    /// Expected live document revision for optimistic CAS check.
    pub expected_document_revision: u64,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListAuditEventsArgs {
    /// Optional document ID filter.
    #[serde(default)]
    pub document_id: Option<String>,
    /// Maximum audit events to return (`1..=200`, default `50`).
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
        )
        .with_output_schema::<GetProposalOutput>(),
        build_tool::<RequestDeleteDocumentArgs>(
            "p2a_request_delete_document",
            "Request deletion of a document (persists pending_approval mcp_delete_request for human approval via Web UI or CLI; never returns approval secret or auto-deletes).",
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
