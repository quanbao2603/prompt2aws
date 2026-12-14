//! Core MCP tool descriptors (`MCP-0`, `M-P1-1`).

pub use super::core_args::{
    CommitProposalArgs, DiffVersionArgs, DuplicateDocumentArgs, ExportArchitectureArgs,
    GenerateArchitecturePreviewArgs, GetHistoryStatusArgs, GetTopologyArgs, ListDocumentsArgs,
    ListPagesArgs, ListVersionsArgs, ProposePageChangeArgs, ProposeTopologyPatchArgs,
    RenderPreviewImageArgs, RequestRestoreVersionArgs, SearchCatalogArgs, ValidateArchitectureArgs,
};
use super::output_schemas::{
    CommitProposalOutput, DiffVersionOutput, DuplicateDocumentOutput, ExportArchitectureOutput,
    GenerateArchitecturePreviewOutput, GetHistoryStatusOutput, GetTopologyOutput,
    ListDocumentsOutput, ListPagesOutput, ListVersionsOutput, ProposePageChangeOutput,
    ProposeTopologyPatchOutput, RenderPreviewImageOutput, RequestRestoreVersionOutput,
    SearchCatalogOutput, ValidateArchitectureOutput,
};
use super::types::{
    build_tool, McpToolAnnotations, RegisteredTool, ToolExecutionPolicy, ToolToolset,
};

pub(super) fn core_registered_tools() -> Vec<RegisteredTool> {
    vec![
        build_tool::<ListDocumentsArgs>(
            "p2a_list_documents",
            "List architecture documents stored in the local workspace (read-only).",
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
        )
        .with_output_schema::<GetTopologyOutput>(),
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
            "Validate and preview a semantic TopologyPatch via wire firewall, Edit Gate, and cost/guardrail preview (persists pending_approval proposal for human approval via Local Web Canvas or CLI; read p2a://schemas/topology-patch for the schema; never returns approval secret or auto-commits).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Propose Topology Patch".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        )
        .with_output_schema::<ProposeTopologyPatchOutput>(),
        build_tool::<GenerateArchitecturePreviewArgs>(
            "p2a_generate_architecture_preview",
            "Generate a validated single- or multi-page AWS architecture preview from a prompt/PRD (persists pending_approval proposal with 15m TTL; bounded <= 256 KiB response; never auto-commits or returns approval secrets).",
            vec![ToolToolset::Core, ToolToolset::Ai],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Generate Architecture Preview".to_string(),
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: true,
            },
        )
        .with_output_schema::<GenerateArchitecturePreviewOutput>(),
        build_tool::<CommitProposalArgs>(
            "p2a_commit_proposal",
            "Commit a human-approved mcp_proposal or long_spec_preview proposal (status=approved_by_human; approval_token_id is optional after Web Canvas or CLI `proposals approve --mark-only`). Do NOT use for mcp_restore_request (use p2a_request_restore_version with proposal_id), mcp_delete_request, or drift_sync_proposal.",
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
            "Create a pending_approval restore request (supply version_id) or execute a human-approved restore request (supply proposal_id after Web Canvas or CLI `proposals approve --mark-only`).",
            vec![ToolToolset::Core],
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            McpToolAnnotations {
                title: "Request Restore Version".to_string(),
                read_only_hint: false,
                destructive_hint: true,
                idempotent_hint: false,
                open_world_hint: false,
            },
        )
        .with_output_schema::<RequestRestoreVersionOutput>(),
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
            "Duplicate an existing architecture document under a new ID at revision 0 without copying pending proposals.",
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
        )
        .with_output_schema::<ProposePageChangeOutput>(),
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
