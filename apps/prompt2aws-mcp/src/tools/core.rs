//! Core MCP tool descriptors, metadata, and handler bindings (`MCP-0`, `M-P1-1`, `S3-5`).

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
use std::sync::Arc;

use super::profiles::ToolProfile;
use super::types::{
    build_tool, ActionScope, McpToolAnnotationsSpec, McpToolEntry, McpToolHandlerFn,
    RegisteredTool, ToolExecutionPolicy, ToolToolset,
};
use crate::handlers::{
    ai_generate, ai_proposals, analysis, documents, export_bundle, pages, versions, visual_preview,
};
use crate::protocol::mcp_apps::{UI_URI_DIAGRAM_VIEWER, UI_URI_PROPOSAL_DIFF};
use crate::protocol::rpc_framing::ToolExecError;
use crate::protocol::tool_router::ToolReplyPayload;

pub(crate) const CORE_TOOL_ENTRIES: &[McpToolEntry] = &[
    build_tool::<ListDocumentsArgs>(
        "p2a_list_documents",
        "List architecture documents stored in the local workspace (read-only).",
        &[ToolToolset::Core],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "List Documents",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            documents::list_documents(&c.queries(), args)
        }),
    )
    .with_output_schema::<ListDocumentsOutput>()
    .with_profiles(&[
        ToolProfile::Minimal,
        ToolProfile::Reviewer,
        ToolProfile::Architect,
        ToolProfile::Iac,
    ]),
    build_tool::<GetTopologyArgs>(
        "p2a_get_topology",
        "Read semantic topology and topology_fingerprint for a document (strips layout_overrides and raw XML).",
        &[ToolToolset::Core],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Get Topology",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            documents::get_topology(&c.queries(), args)
        }),
    )
    .with_output_schema::<GetTopologyOutput>()
    .with_profiles(&[
        ToolProfile::Minimal,
        ToolProfile::Reviewer,
        ToolProfile::Architect,
        ToolProfile::Iac,
    ])
    .with_ui_resource(UI_URI_DIAGRAM_VIEWER),
    build_tool::<SearchCatalogArgs>(
        "p2a_search_catalog",
        "Search AWS Architecture Icons catalog by service alias, acronym, or slug.",
        &[ToolToolset::Core],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Search AWS Catalog",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            Ok(documents::search_catalog(&c.queries(), args))
        }),
    )
    .with_output_schema::<SearchCatalogOutput>()
    .with_profiles(&[ToolProfile::Minimal, ToolProfile::Architect]),
    build_tool::<ValidateArchitectureArgs>(
        "p2a_validate_architecture",
        "Run 4-layer p2a-validator (schema, catalog, AWS scope, best practices) on a document.",
        &[ToolToolset::Core],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Validate Architecture",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            analysis::validate_architecture(&c.queries(), args)
        }),
    )
    .with_output_schema::<ValidateArchitectureOutput>()
    .with_profiles(&[
        ToolProfile::Minimal,
        ToolProfile::Reviewer,
        ToolProfile::Architect,
    ]),
    build_tool::<ProposeTopologyPatchArgs>(
        "p2a_propose_topology_patch",
        "Validate and preview a semantic TopologyPatch via wire firewall, Edit Gate, and cost/guardrail preview (persists pending_approval proposal for human approval via Local Web Canvas or CLI; read p2a://schemas/topology-patch for the schema; never returns approval secret or auto-commits).",
        &[ToolToolset::Core],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Propose Topology Patch",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            ai_proposals::propose_topology_patch(c.propose_patch_deps(), args)
        }),
    )
    .with_output_schema::<ProposeTopologyPatchOutput>()
    .with_profiles(&[ToolProfile::Minimal, ToolProfile::Architect])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<GenerateArchitecturePreviewArgs>(
        "p2a_generate_architecture_preview",
        "Generate a validated single- or multi-page AWS architecture preview from a prompt/PRD (persists pending_approval proposal with 15m TTL; bounded <= 256 KiB response; never auto-commits or returns approval secrets).",
        &[ToolToolset::Core, ToolToolset::Ai],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Generate Architecture Preview",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: true,
        },
        McpToolHandlerFn::Async(|call| {
            Box::pin(async move {
                let (c, args) = call.split()?;
                ai_generate::generate_architecture_preview(
                    c.gen_preview_deps(),
                    args,
                    c.cancel.as_check(),
                    c.progress,
                )
                .await
                .map(ToolReplyPayload::Json)
            })
        }),
    )
    .with_output_schema::<GenerateArchitecturePreviewOutput>()
    .with_profiles(&[ToolProfile::Architect])
    .with_scopes(&[
        ActionScope::WorkspaceWrite,
        ActionScope::NetworkRead,
        ActionScope::ApprovalRequired,
    ])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<CommitProposalArgs>(
        "p2a_commit_proposal",
        "Commit a human-approved mcp_proposal or long_spec_preview proposal (status=approved_by_human; approval_token_id is optional after Web Canvas or CLI `proposals approve --mark-only`). Do NOT use for mcp_restore_request (use p2a_request_restore_version with proposal_id), mcp_delete_request, or drift_sync_proposal.",
        &[ToolToolset::Core],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Commit Approved Proposal",
            read_only_hint: false,
            destructive_hint: true,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            ai_proposals::commit_proposal(c.commit_proposal_deps(), args)
        }),
    )
    .with_output_schema::<CommitProposalOutput>()
    .with_profiles(&[
        ToolProfile::Minimal,
        ToolProfile::Architect,
        ToolProfile::Iac,
    ]),
    build_tool::<ExportArchitectureArgs>(
        "p2a_export_architecture",
        "Export a validated document to SVG/PNG/Draw.io/Mermaid inside the allowlisted workspace.",
        &[ToolToolset::Core],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Export Architecture",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            export_bundle::export_architecture(c.export_deps(), args, c.cancel)
        }),
    )
    .with_output_schema::<ExportArchitectureOutput>()
    .with_profiles(&[ToolProfile::Minimal, ToolProfile::Architect])
    .with_scopes(&[ActionScope::WorkspaceRead, ActionScope::WorkspaceExport]),
    build_tool::<ListVersionsArgs>(
        "p2a_list_versions",
        "List immutable version history snapshots for a document (read-only).",
        &[ToolToolset::Core],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "List Document Versions",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            versions::list_versions(&c.version_history(), args)
        }),
    )
    .with_output_schema::<ListVersionsOutput>()
    .with_profiles(&[ToolProfile::Reviewer]),
    build_tool::<RequestRestoreVersionArgs>(
        "p2a_request_restore_version",
        "Create a pending_approval restore request (supply version_id) or execute a human-approved restore request (supply proposal_id after Web Canvas or CLI `proposals approve --mark-only`).",
        &[ToolToolset::Core],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Request Restore Version",
            read_only_hint: false,
            destructive_hint: true,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            versions::request_restore_version(c.restore_version_deps(), args)
        }),
    )
    .with_output_schema::<RequestRestoreVersionOutput>()
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<ListPagesArgs>(
        "p2a_list_pages",
        "List page IDs, names, flow directions, profiles, and element counts for a document (read-only).",
        &[ToolToolset::Core],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "List Document Pages",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            documents::list_pages(&c.queries(), args)
        }),
    )
    .with_output_schema::<ListPagesOutput>()
    .with_profiles(&[ToolProfile::Reviewer, ToolProfile::Architect]),
    build_tool::<DiffVersionArgs>(
        "p2a_diff_version",
        "Compute bounded restore-direction diff summary between a historical version and the live document without exposing full snapshot or layout geometry (read-only).",
        &[ToolToolset::Core],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Diff Document Version",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            versions::diff_version(&c.version_history(), args)
        }),
    )
    .with_output_schema::<DiffVersionOutput>()
    .with_profiles(&[ToolProfile::Reviewer]),
    build_tool::<DuplicateDocumentArgs>(
        "p2a_duplicate_document",
        "Duplicate an existing architecture document under a new ID at revision 0 without copying pending proposals.",
        &[ToolToolset::Core],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Duplicate Document",
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            documents::duplicate_document(&c.commands(), c.ctx.actor(), args)
        }),
    )
    .with_output_schema::<DuplicateDocumentOutput>()
    .with_scopes(&[ActionScope::WorkspaceWrite]),
    build_tool::<GetHistoryStatusArgs>(
        "p2a_get_history_status",
        "Inspect logical Undo/Redo history cursor status (current_version_id, can_undo, can_redo, redo_count, target IDs) for a document (read-only).",
        &[ToolToolset::Core],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Get Document History Status",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            versions::get_history_status(&c.queries(), &c.version_history(), args)
        }),
    )
    .with_output_schema::<GetHistoryStatusOutput>()
    .with_profiles(&[ToolProfile::Reviewer]),
    build_tool::<ProposePageChangeArgs>(
        "p2a_propose_page_change",
        "Validate and propose adding, renaming, or deleting a document page (persists pending_approval TopologyPatch proposal for human approval; never auto-commits or deletes the sole remaining page).",
        &[ToolToolset::Core],
        ToolExecutionPolicy::MutatesWorkspaceOrDb,
        McpToolAnnotationsSpec {
            title: "Propose Page Change",
            read_only_hint: false,
            destructive_hint: true,
            idempotent_hint: false,
            open_world_hint: false,
        },
        McpToolHandlerFn::Sync(|call| {
            let (c, args) = call.split()?;
            pages::propose_page_change(c.propose_page_deps(), args)
        }),
    )
    .with_output_schema::<ProposePageChangeOutput>()
    .with_profiles(&[ToolProfile::Architect])
    .with_ui_resource(UI_URI_PROPOSAL_DIFF),
    build_tool::<RenderPreviewImageArgs>(
        "p2a_render_preview_image",
        "Render a bounded offline PNG visual preview image (multimodal text + image content, <= 512 KiB JSON-RPC frame) for a live document or pending/approved proposal (read-only).",
        &[ToolToolset::Core],
        ToolExecutionPolicy::ReadOnlyCompute,
        McpToolAnnotationsSpec {
            title: "Render Preview Image",
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        McpToolHandlerFn::Async(|call| {
            Box::pin(async move {
                let (c, parsed) = call.split()?;
                let permit =
                    visual_preview::acquire_preview_permit_async(c.ctx.progress(), c.cancel)
                        .await?;
                let services = Arc::clone(c.ctx.services());
                let req_id = c.req_id.clone();
                let era = c.protocol_era;
                let cancel = c.cancel.clone();
                match tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    visual_preview::render_preview_image_with_permit(
                        &services.document_queries(),
                        &services.proposal_workflow(),
                        &services.render_export(),
                        parsed,
                        &req_id,
                        era,
                        cancel.as_check(),
                    )
                })
                .await
                {
                    Ok(res) => res,
                    Err(_) => Err(ToolExecError::internal(
                        "INTERNAL_WORKER_ERROR",
                        "internal MCP preview worker join error",
                    )),
                }
            })
        }),
    )
    .with_output_schema::<RenderPreviewImageOutput>()
    .with_profiles(&[
        ToolProfile::Minimal,
        ToolProfile::Reviewer,
        ToolProfile::Architect,
    ])
    .with_ui_resource(UI_URI_DIAGRAM_VIEWER),
];

pub(super) fn core_registered_tools() -> Vec<RegisteredTool> {
    CORE_TOOL_ENTRIES
        .iter()
        .map(McpToolEntry::to_registered_tool)
        .collect()
}
