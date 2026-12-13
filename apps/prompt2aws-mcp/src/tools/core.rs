//! Core MCP tool argument schemas and descriptors (`MCP-0`).

use schemars::JsonSchema;
use serde::Deserialize;

use super::output_schemas::{
    CommitProposalOutput, DiffVersionOutput, DuplicateDocumentOutput, ExportArchitectureOutput,
    GetHistoryStatusOutput, ListDocumentsOutput, ListPagesOutput, ListVersionsOutput,
    RenderPreviewImageOutput, SearchCatalogOutput, ValidateArchitectureOutput,
};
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
    /// Optional section pagination: `summary | containers | nodes | edges | annotations` (strips layout_overrides).
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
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
    /// Target format: `svg | png | drawio | drawio_xml | mermaid | yaml | json | drawio_multipage`.
    pub format: String,
    /// Workspace-relative output path (absolute paths and `..` traversal are rejected).
    pub out_relative_path: String,
    #[serde(default)]
    pub page_id: Option<String>,
    /// Optional visual theme: `aws_official | minimal_bw | dark` (`aws_official` only for drawio_multipage/yaml/json/mermaid).
    #[serde(default)]
    pub theme: Option<String>,
    /// Optional edge routing style: `orthogonal | smooth_step | smooth-step | bezier | straight` (default `orthogonal`).
    #[serde(default)]
    pub edge_routing: Option<String>,
    /// Optional raster scale factor (`1.0..=4.0`, valid ONLY for `png`; other formats reject `scale != 1.0`).
    #[serde(default)]
    pub scale: Option<f32>,
    #[serde(default)]
    pub strict_aws: Option<bool>,
    #[serde(default)]
    pub block_on_errors: Option<bool>,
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

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListPagesArgs {
    pub document_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DiffVersionArgs {
    pub document_id: String,
    pub version_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DuplicateDocumentArgs {
    pub document_id: String,
    #[serde(default)]
    pub title: Option<String>,
}

/// Read-only logical Undo/Redo cursor status (`document_history_cursor`, DB v7+).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetHistoryStatusArgs {
    pub document_id: String,
}

/// Propose adding, renaming, or deleting a page via human-approval proposal (never auto-commits).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposePageChangeArgs {
    pub document_id: String,
    /// Page mutation action: `add | rename | delete`.
    pub action: String,
    /// Target page ID (required for `rename`/`delete`; optional safe slug for `add`).
    #[serde(default)]
    pub page_id: Option<String>,
    /// Page display name (`1..=120` chars; required for `add`/`rename`).
    #[serde(default)]
    pub page_name: Option<String>,
    /// Optional flow direction (`LR | TB | RL | BT` for `add`, default `LR`).
    #[serde(default)]
    pub direction: Option<String>,
    /// Optional expected document revision for optimistic CAS pre-check.
    #[serde(default)]
    pub expected_document_revision: Option<u64>,
}

/// Render bounded offline PNG visual preview for a live document or pending proposal (`M2-1`, read-only).
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct RenderPreviewImageArgs {
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub proposal_id: Option<String>,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub edge_routing: Option<String>,
    #[serde(default)]
    pub scale: Option<f32>,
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
        )
        .with_output_schema::<ListDocumentsOutput>(),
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
        )
        .with_output_schema::<SearchCatalogOutput>(),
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
        )
        .with_output_schema::<ValidateArchitectureOutput>(),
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
        )
        .with_output_schema::<CommitProposalOutput>(),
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
        )
        .with_output_schema::<ExportArchitectureOutput>(),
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
        )
        .with_output_schema::<ListVersionsOutput>(),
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
        build_tool::<ListPagesArgs>(
            "p2a_list_pages",
            "List page IDs, names, flow directions, profiles, and element counts for a document (read-only).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "List Document Pages".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<ListPagesOutput>(),
        build_tool::<DiffVersionArgs>(
            "p2a_diff_version",
            "Compute bounded restore-direction diff summary between a historical version and the live document without exposing full snapshot or layout geometry (read-only).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Diff Document Version".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<DiffVersionOutput>(),
        build_tool::<DuplicateDocumentArgs>(
            "p2a_duplicate_document",
            "Duplicate an existing architecture document under a new ID at revision 0 without copying runtime_runs.",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Duplicate Document".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        )
        .with_output_schema::<DuplicateDocumentOutput>(),
        build_tool::<GetHistoryStatusArgs>(
            "p2a_get_history_status",
            "Inspect logical Undo/Redo history cursor status (current_version_id, can_undo, can_redo, redo_count, target IDs) for a document (read-only).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Get Document History Status".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<GetHistoryStatusOutput>(),
        build_tool::<ProposePageChangeArgs>(
            "p2a_propose_page_change",
            "Validate and propose adding, renaming, or deleting a document page (persists pending_approval TopologyPatch proposal for human approval; never auto-commits or deletes the sole remaining page).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Propose Page Change".to_string(),
                read_only_hint: false,
                destructive_hint: true,
                idempotent_hint: false,
                open_world_hint: false,
            },
        ),
        build_tool::<RenderPreviewImageArgs>(
            "p2a_render_preview_image",
            "Render a bounded offline PNG visual preview image (multimodal text + image content, <= 512 KiB JSON-RPC frame) for a live document or pending/approved proposal (read-only).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::ReadOnlyCompute,
            McpToolAnnotations {
                title: "Render Preview Image".to_string(),
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        )
        .with_output_schema::<RenderPreviewImageOutput>(),
    ]
}
