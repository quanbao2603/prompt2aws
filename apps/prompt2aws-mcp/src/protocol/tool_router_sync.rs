//! Sync `tools/call` dispatch and typed-argument validation (`isError: true` recovery) (`M-P1-2`).

use p2a_ports::CancellationCheck;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::protocol::dispatch::QueuedWorkItem;
use crate::protocol::rpc_framing::{json_rpc_error_value, parse_args, ToolExecError};
use crate::protocol::tool_router::{
    prepare_tool_call, wrap_tool_payload_reply_for_era, wrap_tool_reply_for_era, EitherErr,
};
use crate::protocol::McpExecutionContext;

pub(crate) fn invalid_tool_args_error(tool_name: &str, msg: &str) -> ToolExecError {
    let err = ToolExecError::invalid_input("INVALID_TOOL_ARGUMENTS", msg.to_string());
    if tool_name == "p2a_propose_topology_patch" {
        err.with_recovery(
            "Check parameter types or read p2a://schemas/topology-patch for the TopologyPatch schema and 1-op examples.",
            Some("resources/read"),
            Some(json!({
                "tool": tool_name,
                "schema_uri": "p2a://schemas/topology-patch"
            })),
        )
    } else {
        err.with_recovery(
            format!(
                "Inspect parameter types, required fields, and enum values for '{tool_name}' via tools/list."
            ),
            None,
            Some(json!({ "tool": tool_name })),
        )
    }
}

pub(crate) fn parse_tool_args<T: DeserializeOwned>(
    tool_name: &str,
    args: Value,
) -> Result<T, ToolExecError> {
    parse_args(args).map_err(|(_code, msg)| invalid_tool_args_error(tool_name, &msg))
}

pub(crate) fn execute_sync_tool_call(work: &QueuedWorkItem) -> Value {
    let (name, args) = match prepare_tool_call(work) {
        Ok(pair) => pair,
        Err(EitherErr::Proto((code, msg))) => {
            return json_rpc_error_value(work.req_id.clone(), code, &msg);
        }
        Err(EitherErr::Tool(err)) => {
            return wrap_tool_reply_for_era(&work.req_id, work.protocol_era, Err(err));
        }
    };
    let cancel: &dyn CancellationCheck = work.cancel_signal.as_check();
    if name == "p2a_render_preview_image" {
        let parsed = match parse_tool_args(name, args) {
            Ok(a) => a,
            Err(err) => {
                return wrap_tool_reply_for_era(&work.req_id, work.protocol_era, Err(err));
            }
        };
        let res = work.ctx.tool_render_preview_image_for_era(
            parsed,
            &work.req_id,
            work.protocol_era,
            cancel,
        );
        return wrap_tool_payload_reply_for_era(&work.req_id, work.protocol_era, res);
    }
    let res = match dispatch_sync_tool(&work.ctx, name, args, cancel) {
        Ok(r) => r,
        Err((code, msg)) => return json_rpc_error_value(work.req_id.clone(), code, &msg),
    };
    wrap_tool_reply_for_era(&work.req_id, work.protocol_era, res)
}

fn dispatch_sync_tool(
    ctx: &McpExecutionContext,
    name: &str,
    args: Value,
    cancel: &dyn CancellationCheck,
) -> Result<Result<Value, ToolExecError>, (i32, String)> {
    macro_rules! call_arg {
        ($call:expr) => {
            match parse_tool_args(name, args) {
                Ok(a) => $call(a),
                Err(e) => Err(e),
            }
        };
    }

    let res = match name {
        "p2a_list_documents" => call_arg!(|a| ctx.tool_list_documents(a)),
        "p2a_get_topology" => call_arg!(|a| ctx.tool_get_topology(a)),
        "p2a_list_pages" => call_arg!(|a| ctx.tool_list_pages(a)),
        "p2a_propose_page_change" => call_arg!(|a| ctx.tool_propose_page_change(a)),
        "p2a_duplicate_document" => call_arg!(|a| ctx.tool_duplicate_document(a)),
        "p2a_search_catalog" => call_arg!(|a| Ok(ctx.tool_search_catalog(a))),
        "p2a_validate_architecture" => call_arg!(|a| ctx.tool_validate_architecture(a)),
        "p2a_propose_topology_patch" => call_arg!(|a| ctx.tool_propose_topology_patch(a)),
        "p2a_commit_proposal" => call_arg!(|a| ctx.tool_commit_proposal(a)),
        "p2a_export_architecture" => call_arg!(|a| ctx.tool_export_architecture(a, cancel)),
        "p2a_list_versions" => call_arg!(|a| ctx.tool_list_versions(a)),
        "p2a_get_history_status" => call_arg!(|a| ctx.tool_get_history_status(a)),
        "p2a_diff_version" => call_arg!(|a| ctx.tool_diff_version(a)),
        "p2a_request_restore_version" => call_arg!(|a| ctx.tool_request_restore_version(a)),
        "p2a_list_proposals" => call_arg!(|a| ctx.tool_list_proposals(a)),
        "p2a_get_proposal" => call_arg!(|a| ctx.tool_get_proposal(a)),
        "p2a_request_delete_document" => call_arg!(|a| ctx.tool_request_delete_document(a)),
        "p2a_list_audit_events" => call_arg!(|a| ctx.tool_list_audit_events(a)),
        "p2a_list_model_profiles" => call_arg!(|a| ctx.tool_list_model_profiles(a)),
        "p2a_create_document" => call_arg!(|a| ctx.tool_create_document(a)),
        "p2a_generate_terraform" => call_arg!(|a| ctx.tool_generate_terraform(a)),
        "p2a_estimate_pricing" => call_arg!(|a| ctx.tool_estimate_pricing(a)),
        "p2a_run_simulation" => call_arg!(|a| ctx.tool_run_simulation(a, cancel)),
        "p2a_render_layout_summary" => call_arg!(|a| ctx.tool_render_layout_summary(a, cancel)),
        "p2a_import_drawio_preview" => call_arg!(|a| ctx.tool_import_drawio_preview(a)),
        "p2a_import_document_preview" => call_arg!(|a| ctx.tool_import_document_preview(a)),
        "p2a_review_architecture" => call_arg!(|a| ctx.tool_review_architecture(a)),
        "p2a_evaluate_guardrails" => call_arg!(|a| ctx.tool_evaluate_guardrails(a)),
        "p2a_validate_iac" => call_arg!(|a| ctx.tool_validate_iac(a)),
        "p2a_import_iac_preview" => call_arg!(|a| ctx.tool_import_iac_preview(a)),
        "p2a_import_cloudformation_preview" => call_arg!(|a| ctx.tool_import_cfn_preview(a)),
        "p2a_compare_sources" => call_arg!(|a| ctx.tool_compare_sources(a)),
        "p2a_propose_diagram_to_iac" => call_arg!(|a| ctx.tool_propose_diagram_to_iac(a)),
        "p2a_propose_iac_to_diagram" => call_arg!(|a| ctx.tool_propose_iac_to_diagram(a)),
        "p2a_get_drift_report" => call_arg!(|a| ctx.tool_get_drift_report(a)),
        "p2a_preview_finding_autofix" => {
            call_arg!(|a| ctx.tool_preview_finding_autofix(a, cancel))
        }
        "p2a_list_workspace_iac_files" => call_arg!(|a| ctx.tool_list_workspace_iac_files(a)),
        "p2a_compare_workspace_drift" => call_arg!(|a| ctx.tool_compare_workspace_drift(a)),
        unknown => return Err((-32601, format!("unknown MCP tool '{unknown}'"))),
    };
    Ok(res)
}
