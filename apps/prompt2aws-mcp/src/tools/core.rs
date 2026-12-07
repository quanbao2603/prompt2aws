//! Core MCP tool argument schemas and descriptors (`MCP-0`).

use schemars::JsonSchema;
use serde::Deserialize;

use super::types::{
    build_tool, McpToolAnnotations, RegisteredTool, ToolExecutionPolicy, ToolToolset,
};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListDocumentsArgs {
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<usize>,
    #[serde(default)]
    pub cursor: Option<String>,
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

/// Generate a validated single- or multi-page architecture preview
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
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RequestRestoreVersionArgs {
    pub document_id: String,
    pub version_id: String,
    pub expected_document_revision: u64,
    #[serde(default)]
    pub approval_token_id: Option<String>,
}

pub(super) fn core_registered_tools() -> Vec<RegisteredTool> {
    vec![
        build_tool::<ListDocumentsArgs>(
            "p2a_list_documents",
            "List architecture documents stored in the local SQLite workspace (read-only).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "List Documents".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        ),
        build_tool::<GetTopologyArgs>(
            "p2a_get_topology",
            "Read semantic topology and topology_fingerprint for a document (strips layout_overrides and raw XML).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Get Topology".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        ),
        build_tool::<SearchCatalogArgs>(
            "p2a_search_catalog",
            "Search AWS Architecture Icons catalog by service alias, acronym, or slug.",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Search AWS Catalog".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        ),
        build_tool::<ValidateArchitectureArgs>(
            "p2a_validate_architecture",
            "Run 4-layer p2a-validator (schema, catalog, AWS scope, best practices) on a document.",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Validate Architecture".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        ),
        build_tool::<ProposeTopologyPatchArgs>(
            "p2a_propose_topology_patch",
            "Validate and preview a semantic TopologyPatch via wire firewall + Edit Gate (persists pending_approval proposal in SQLite for human approval via Local Web UI or CLI; never returns approval secret or auto-commits).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Propose Topology Patch".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        ),
        build_tool::<GenerateArchitecturePreviewArgs>(
            "p2a_generate_architecture_preview",
            "Generate a validated single- or multi-page AWS architecture preview from a prompt/PRD (persists pending_approval proposal in runtime_runs with 15m TTL; bounded <= 256 KiB response; never auto-commits or returns approval secrets).",
            vec![ToolToolset::Core, ToolToolset::Ai],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Generate Architecture Preview".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: true,
            },
        ),
        build_tool::<CommitProposalArgs>(
            "p2a_commit_proposal",
            "Commit a human-approved proposal (status=approved_by_human) after verifying its cryptographic HMAC approval token and Edit Gate (survives MCP restarts; rejects pending_approval self-approval and replays).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Commit Approved Proposal".to_string(),
                read_only_hint: false,
                destructive_hint: true,
                idempotent_hint: false,
                open_world_hint: false,
            },
        ),
        build_tool::<ExportArchitectureArgs>(
            "p2a_export_architecture",
            "Export a validated document to SVG/PNG/Draw.io/Mermaid inside the allowlisted workspace.",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Export Architecture".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        ),
        build_tool::<ListVersionsArgs>(
            "p2a_list_versions",
            "List immutable version history snapshots for a document (read-only).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "List Document Versions".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        ),
        build_tool::<RequestRestoreVersionArgs>(
            "p2a_request_restore_version",
            "Request restoring a historical snapshot (persists pending_approval request for human approval via Local Web UI or CLI; executes only after human approval and cryptographic token verification).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Request Restore Version".to_string(),
                read_only_hint: false,
                destructive_hint: true,
                idempotent_hint: false,
                open_world_hint: false,
            },
        ),
    ]
}
