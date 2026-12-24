//! Sync/async tool dispatch by tool name over `MCP_TOOL_REGISTRY` (`S3-5`, `S4-2`).

use p2a_ports::BoxFuture;
use serde_json::Value;

use super::ai;
use super::analysis;
use super::analysis::proposals as analysis_proposal;
use super::call_ctx::{McpAsyncCall, McpSyncCall};
use super::documents;
use super::documents::export_bundle;
use super::documents::import_preview;
use super::documents::pages;
use super::documents::proposals;
use super::documents::versions;
use super::documents::visual_preview;
use super::workbench;
use crate::rpc_framing::{ToolExecError, ToolReplyPayload};

#[cfg(test)]
const ALL_HANDLED_TOOLS: &[&str] = &[
    // AI
    "p2a_ask_architecture",
    "p2a_propose_ai_edit",
    "p2a_list_model_profiles",
    "p2a_distill_spec",
    // Core
    "p2a_list_documents",
    "p2a_get_topology",
    "p2a_search_catalog",
    "p2a_validate_architecture",
    "p2a_propose_topology_patch",
    "p2a_generate_architecture_preview",
    "p2a_commit_proposal",
    "p2a_export_architecture",
    "p2a_list_versions",
    "p2a_request_restore_version",
    "p2a_list_pages",
    "p2a_diff_version",
    "p2a_duplicate_document",
    "p2a_get_history_status",
    "p2a_propose_page_change",
    "p2a_render_preview_image",
    // ECA
    "p2a_review_architecture",
    "p2a_review_aws_live",
    "p2a_evaluate_guardrails",
    "p2a_validate_iac",
    "p2a_import_iac_preview",
    "p2a_import_cloudformation_preview",
    "p2a_compare_sources",
    "p2a_propose_diagram_to_iac",
    "p2a_propose_iac_to_diagram",
    "p2a_get_drift_report",
    "p2a_preview_finding_autofix",
    "p2a_list_workspace_iac_files",
    "p2a_compare_workspace_drift",
    // Lifecycle
    "p2a_list_proposals",
    "p2a_get_proposal",
    "p2a_request_delete_document",
    "p2a_list_audit_events",
    // Workbench
    "p2a_create_document",
    "p2a_generate_terraform",
    "p2a_estimate_pricing",
    "p2a_run_simulation",
    "p2a_discover_preview",
    "p2a_render_layout_summary",
    "p2a_import_drawio_preview",
    "p2a_import_document_preview",
    "p2a_import_mermaid_preview",
    "p2a_generate_spec",
    "p2a_ministack_sandbox",
];

#[cfg(test)]
pub(crate) fn has_registered_handler(tool_name: &str) -> bool {
    ALL_HANDLED_TOOLS.contains(&tool_name)
}

pub(crate) fn dispatch_sync_tool(call: McpSyncCall<'_>) -> Result<Value, ToolExecError> {
    let tool_name = call.tool_name;
    match tool_name {
        "p2a_list_model_profiles" | "p2a_propose_topology_patch" | "p2a_commit_proposal" => {
            ai::dispatch_sync(call)
        }
        "p2a_list_documents" => {
            let (c, args) = call.split()?;
            documents::list_documents(&c.queries(), args)
        }
        "p2a_get_topology" => {
            let (c, args) = call.split()?;
            documents::get_topology(&c.queries(), args)
        }
        "p2a_search_catalog" => {
            let (c, args) = call.split()?;
            Ok(documents::search_catalog(&c.queries(), args))
        }
        "p2a_validate_architecture" => {
            let (c, args) = call.split()?;
            analysis::validate_architecture(&c.queries(), args)
        }
        "p2a_export_architecture" => {
            let (c, args) = call.split()?;
            export_bundle::export_architecture(c.export_deps(), args, c.cancel)
        }
        "p2a_list_versions" => {
            let (c, args) = call.split()?;
            versions::list_versions(&c.version_history(), args)
        }
        "p2a_request_restore_version" => {
            let (c, args) = call.split()?;
            versions::request_restore_version(c.restore_version_deps(), args)
        }
        "p2a_list_pages" => {
            let (c, args) = call.split()?;
            documents::list_pages(&c.queries(), args)
        }
        "p2a_diff_version" => {
            let (c, args) = call.split()?;
            versions::diff_version(&c.version_history(), args)
        }
        "p2a_duplicate_document" => {
            let (c, args) = call.split()?;
            documents::duplicate_document(&c.commands(), &c.actor, args)
        }
        "p2a_get_history_status" => {
            let (c, args) = call.split()?;
            versions::get_history_status(&c.queries(), &c.version_history(), args)
        }
        "p2a_propose_page_change" => {
            let (c, args) = call.split()?;
            pages::propose_page_change(c.propose_page_deps(), args)
        }
        "p2a_review_architecture" => {
            let (c, args) = call.split()?;
            analysis::review_architecture(c.architecture_review_deps(), args)
        }
        "p2a_evaluate_guardrails" => {
            let (c, args) = call.split()?;
            analysis::evaluate_guardrails(c.architecture_review_deps(), args)
        }
        "p2a_compare_sources" => {
            let (c, args) = call.split()?;
            analysis_proposal::compare_sources(c.governance_proposal_deps(), args)
        }
        "p2a_get_drift_report" => {
            let (c, args) = call.split()?;
            analysis_proposal::get_drift_report(&c.queries(), &c.governance(), args)
        }
        "p2a_preview_finding_autofix" => {
            let (c, args) = call.split()?;
            analysis_proposal::preview_finding_autofix(c.governance_proposal_deps(), args, c.cancel)
        }
        "p2a_list_proposals" => {
            let (c, args) = call.split()?;
            proposals::list_proposals(&c.proposals(), args)
        }
        "p2a_get_proposal" => {
            let (c, args) = call.split()?;
            proposals::get_proposal(&c.proposals(), c.ctx.policy_view(), args)
        }
        "p2a_request_delete_document" => {
            let (c, args) = call.split()?;
            proposals::request_delete_document(c.delete_document_deps(), args)
        }
        "p2a_create_document" => {
            let (c, args) = call.split()?;
            documents::create_document(&c.commands(), &c.actor, args)
        }
        "p2a_render_layout_summary" => {
            let (c, args) = call.split()?;
            documents::render_layout_summary(&c.queries(), &c.render_export(), args, c.cancel)
        }
        "p2a_import_drawio_preview" => {
            let (c, args) = call.split()?;
            import_preview::import_drawio_preview(c.import_preview_deps(), args)
        }
        "p2a_import_document_preview" => {
            let (c, args) = call.split()?;
            import_preview::import_document_preview(c.import_preview_deps(), args)
        }
        "p2a_import_mermaid_preview" => {
            let (c, args) = call.split()?;
            import_preview::import_mermaid_preview(c.import_preview_deps(), args)
        }
        "p2a_validate_iac"
        | "p2a_import_iac_preview"
        | "p2a_import_cloudformation_preview"
        | "p2a_propose_diagram_to_iac"
        | "p2a_propose_iac_to_diagram"
        | "p2a_list_workspace_iac_files"
        | "p2a_compare_workspace_drift"
        | "p2a_list_audit_events"
        | "p2a_generate_terraform"
        | "p2a_run_simulation"
        | "p2a_generate_spec" => workbench::dispatch_sync(call),
        other => Err(ToolExecError::internal(
            "INTERNAL_DISPATCH",
            format!("unknown or async tool '{other}' routed to sync dispatcher"),
        )),
    }
}

pub(crate) fn dispatch_async_tool<'a>(
    call: McpAsyncCall<'a>,
) -> BoxFuture<'a, Result<ToolReplyPayload, ToolExecError>> {
    let tool_name = call.tool_name;
    match tool_name {
        "p2a_ask_architecture"
        | "p2a_propose_ai_edit"
        | "p2a_distill_spec"
        | "p2a_generate_architecture_preview" => ai::dispatch_async(call),
        "p2a_render_preview_image" => Box::pin(async move {
            let (c, parsed) = call.split()?;
            let permit = c.ctx.acquire_preview_permit(c.cancel).await?;
            let req_id = c.req_id.clone();
            let era = c.protocol_era;
            let cancel = c.cancel.clone();
            let ctx_owned = c.ctx.clone();
            match tokio::task::spawn_blocking(move || {
                let _permit = permit;
                visual_preview::render_preview_image_with_permit(
                    &ctx_owned.document_queries(),
                    &ctx_owned.proposal_workflow(),
                    &ctx_owned.render_export(),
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
        }),
        "p2a_review_aws_live" => Box::pin(async move {
            let (c, args) = call.split()?;
            analysis::review_aws_live(c.architecture_review_deps(), args)
                .await
                .map(ToolReplyPayload::Json)
        }),
        "p2a_estimate_pricing" | "p2a_discover_preview" | "p2a_ministack_sandbox" => {
            workbench::dispatch_async(call)
        }
        other => {
            let msg = format!("unknown or sync tool '{other}' routed to async dispatcher");
            Box::pin(async move { Err(ToolExecError::internal("INTERNAL_DISPATCH", msg)) })
        }
    }
}
