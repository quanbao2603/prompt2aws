//! Sync/async MCP method & tool call router (`dispatch` -> `handlers`).

use p2a_ai::AiProgressSink;
use p2a_ports::CancellationCheck;
use serde_json::{json, Value};

use crate::protocol::budget::{
    decode_cursor, finalize_tool_result_frame, format_rpc_reply_value, format_tool_error_result,
    hash_filter_parts, insert_next_cursor, paginate_slice, DEFAULT_LIST_PAGE_SIZE,
    MAX_LIST_PAGE_SIZE,
};
use crate::protocol::dispatch::{finish_active_request, QueuedWorkItem};
use crate::protocol::prompts::{handle_prompts_get, handle_prompts_list};
use crate::protocol::rpc_framing::{json_rpc_error_value, parse_args, ToolExecError};
use crate::protocol::McpExecutionContext;
use crate::tools::{
    find_enabled_tool, registered_tools_for, toolsets_filter_key, ToolExecutionPolicy,
    MCP_TOOL_SCHEMA_VERSION,
};

enum EitherErr {
    Proto((i32, String)),
    Tool(ToolExecError),
}

pub(crate) fn execute_work_sync(work: &QueuedWorkItem) -> Value {
    let reply = match work.method.as_str() {
        "tools/list" => wrap_rpc_reply(&work.req_id, handle_tools_list(&work.ctx, &work.params)),
        "resources/list" => {
            wrap_rpc_reply(&work.req_id, work.ctx.handle_resources_list(&work.params))
        }
        "resources/templates/list" => wrap_rpc_reply(
            &work.req_id,
            work.ctx.handle_resources_templates_list(&work.params),
        ),
        "resources/read" => {
            wrap_rpc_reply(&work.req_id, work.ctx.handle_resources_read(&work.params))
        }
        "prompts/list" => {
            let res = work
                .ctx
                .shared
                .control
                .lock()
                .map(|c| c.enabled_toolsets.clone())
                .map_err(|_| (-32603, "internal session lock error".to_string()))
                .and_then(|enabled| handle_prompts_list(&work.params, &enabled));
            wrap_rpc_reply(&work.req_id, res)
        }
        "prompts/get" => {
            let res = work
                .ctx
                .shared
                .control
                .lock()
                .map(|c| c.enabled_toolsets.clone())
                .map_err(|_| (-32603, "internal session lock error".to_string()))
                .and_then(|enabled| handle_prompts_get(&work.params, &enabled));
            wrap_rpc_reply(&work.req_id, res)
        }
        "tools/call" => execute_sync_tool_call(work),
        other => json_rpc_error_value(
            work.req_id.clone(),
            -32601,
            &format!("Method not found: '{other}'"),
        ),
    };
    finish_active_request(&work.ctx.shared, &work.req_key);
    reply
}

pub(crate) async fn execute_work_async(
    work: &QueuedWorkItem,
    progress: &dyn AiProgressSink,
) -> Value {
    let res = match prepare_tool_call(work) {
        Ok((name, args)) => match name {
            "p2a_generate_architecture_preview" => match parse_args(args) {
                Ok(a) => {
                    work.ctx
                        .tool_generate_architecture_preview_async(
                            a,
                            work.cancel_flag.as_ref(),
                            progress,
                        )
                        .await
                }
                Err((code, msg)) => {
                    finish_active_request(&work.ctx.shared, &work.req_key);
                    return json_rpc_error_value(work.req_id.clone(), code, &msg);
                }
            },
            "p2a_discover_preview" => match parse_args(args) {
                Ok(a) => {
                    work.ctx
                        .tool_discover_preview_async(a, work.cancel_flag.as_ref())
                        .await
                }
                Err((code, msg)) => {
                    finish_active_request(&work.ctx.shared, &work.req_key);
                    return json_rpc_error_value(work.req_id.clone(), code, &msg);
                }
            },
            "p2a_ask_architecture" => match parse_args(args) {
                Ok(a) => {
                    work.ctx
                        .tool_ask_architecture_async(a, work.cancel_flag.as_ref(), progress)
                        .await
                }
                Err((code, msg)) => {
                    finish_active_request(&work.ctx.shared, &work.req_key);
                    return json_rpc_error_value(work.req_id.clone(), code, &msg);
                }
            },
            "p2a_propose_ai_edit" => match parse_args(args) {
                Ok(a) => {
                    work.ctx
                        .tool_propose_ai_edit_async(a, work.cancel_flag.as_ref(), progress)
                        .await
                }
                Err((code, msg)) => {
                    finish_active_request(&work.ctx.shared, &work.req_key);
                    return json_rpc_error_value(work.req_id.clone(), code, &msg);
                }
            },
            _ => Err(ToolExecError::internal(
                "INTERNAL_DISPATCH",
                "non-async tool routed to async worker",
            )),
        },
        Err(EitherErr::Proto((code, msg))) => {
            finish_active_request(&work.ctx.shared, &work.req_key);
            return json_rpc_error_value(work.req_id.clone(), code, &msg);
        }
        Err(EitherErr::Tool(err)) => Err(err),
    };

    finish_active_request(&work.ctx.shared, &work.req_key);
    wrap_tool_reply(&work.req_id, res)
}

pub(crate) fn wrap_tool_reply(req_id: &Value, res: Result<Value, ToolExecError>) -> Value {
    match res {
        Ok(payload) => {
            let text = serde_json::to_string(&payload).unwrap_or_else(|_| payload.to_string());
            match finalize_tool_result_frame(req_id, false, text, payload) {
                Ok(val) => json!({ "jsonrpc": "2.0", "id": req_id, "result": val }),
                Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
            }
        }
        Err(tool_err) => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": format_tool_error_result(req_id, tool_err)
        }),
    }
}

fn wrap_rpc_reply(req_id: &Value, res: Result<Value, (i32, String)>) -> Value {
    match res.and_then(|v| format_rpc_reply_value(req_id, v)) {
        Ok(v) => v,
        Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
    }
}

fn handle_tools_list(ctx: &McpExecutionContext, params: &Value) -> Result<Value, (i32, String)> {
    let limit = match params.get("limit") {
        Some(v) => {
            let raw = v.as_u64().ok_or_else(|| {
                (
                    -32602,
                    "invalid 'limit': expected positive integer".to_string(),
                )
            })?;
            (raw as usize).clamp(1, MAX_LIST_PAGE_SIZE)
        }
        None => DEFAULT_LIST_PAGE_SIZE,
    };
    let enabled = ctx
        .shared
        .control
        .lock()
        .map(|c| c.enabled_toolsets.clone())
        .map_err(|_| (-32603, "internal session lock error".to_string()))?;
    let toolset_key = toolsets_filter_key(&enabled);
    let filter_hash = hash_filter_parts(&["tools/list", &toolset_key, &limit.to_string()]);
    let offset = match params.get("cursor") {
        Some(v) => {
            let cursor_str = v
                .as_str()
                .ok_or_else(|| (-32602, "invalid 'cursor': expected string".to_string()))?;
            decode_cursor(cursor_str, "tools/list", &filter_hash)?
        }
        None => 0,
    };

    let tools = registered_tools_for(&enabled);
    let (page, next_cursor) = paginate_slice(&tools, offset, limit, "tools/list", &filter_hash);
    let mut obj = serde_json::Map::new();
    obj.insert("tools".to_string(), json!(page));
    obj.insert(
        "x-p2a-schema-version".to_string(),
        json!(MCP_TOOL_SCHEMA_VERSION),
    );
    insert_next_cursor(&mut obj, next_cursor.as_deref());
    Ok(Value::Object(obj))
}

fn prepare_tool_call(work: &QueuedWorkItem) -> Result<(&str, Value), EitherErr> {
    let name = work
        .params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| EitherErr::Proto((-32602, "missing tool 'name'".to_string())))?;
    let (enabled, read_only) = work
        .ctx
        .shared
        .control
        .lock()
        .map(|c| (c.enabled_toolsets.clone(), c.read_only))
        .map_err(|_| EitherErr::Proto((-32603, "internal session lock error".to_string())))?;

    let Some(tool_entry) = find_enabled_tool(name, &enabled) else {
        return Err(EitherErr::Proto((
            -32601,
            format!("unknown or disabled MCP tool '{name}'"),
        )));
    };
    if work.cancel_flag.is_cancelled() {
        return Err(EitherErr::Tool(ToolExecError::cancelled()));
    }
    if read_only && tool_entry.policy == ToolExecutionPolicy::MutatesWorkspaceOrDb {
        return Err(EitherErr::Tool(ToolExecError::read_only(name)));
    }
    let args = work
        .params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    Ok((name, args))
}

fn execute_sync_tool_call(work: &QueuedWorkItem) -> Value {
    let (name, args) = match prepare_tool_call(work) {
        Ok(pair) => pair,
        Err(EitherErr::Proto((code, msg))) => {
            return json_rpc_error_value(work.req_id.clone(), code, &msg);
        }
        Err(EitherErr::Tool(err)) => return wrap_tool_reply(&work.req_id, Err(err)),
    };
    let cancel: &dyn CancellationCheck = work.cancel_flag.as_ref();
    let res = match dispatch_sync_tool(&work.ctx, name, args, cancel) {
        Ok(r) => r,
        Err((code, msg)) => return json_rpc_error_value(work.req_id.clone(), code, &msg),
    };
    wrap_tool_reply(&work.req_id, res)
}

fn dispatch_sync_tool(
    ctx: &McpExecutionContext,
    name: &str,
    args: Value,
    cancel: &dyn CancellationCheck,
) -> Result<Result<Value, ToolExecError>, (i32, String)> {
    let res = match name {
        "p2a_list_documents" => ctx.tool_list_documents(parse_args(args)?),
        "p2a_get_topology" => ctx.tool_get_topology(parse_args(args)?),
        "p2a_list_pages" => ctx.tool_list_pages(parse_args(args)?),
        "p2a_duplicate_document" => ctx.tool_duplicate_document(parse_args(args)?),
        "p2a_search_catalog" => Ok(ctx.tool_search_catalog(parse_args(args)?)),
        "p2a_validate_architecture" => ctx.tool_validate_architecture(parse_args(args)?),
        "p2a_propose_topology_patch" => ctx.tool_propose_topology_patch(parse_args(args)?),
        "p2a_commit_proposal" => ctx.tool_commit_proposal(parse_args(args)?),
        "p2a_export_architecture" => ctx.tool_export_architecture(parse_args(args)?, cancel),
        "p2a_list_versions" => ctx.tool_list_versions(parse_args(args)?),
        "p2a_diff_version" => ctx.tool_diff_version(parse_args(args)?),
        "p2a_request_restore_version" => ctx.tool_request_restore_version(parse_args(args)?),
        "p2a_list_proposals" => ctx.tool_list_proposals(parse_args(args)?),
        "p2a_get_proposal" => ctx.tool_get_proposal(parse_args(args)?),
        "p2a_request_delete_document" => ctx.tool_request_delete_document(parse_args(args)?),
        "p2a_list_audit_events" => ctx.tool_list_audit_events(parse_args(args)?),
        "p2a_list_model_profiles" => ctx.tool_list_model_profiles(parse_args(args)?),
        "p2a_create_document" => ctx.tool_create_document(parse_args(args)?),
        "p2a_generate_terraform" => ctx.tool_generate_terraform(parse_args(args)?),
        "p2a_estimate_pricing" => ctx.tool_estimate_pricing(parse_args(args)?),
        "p2a_run_simulation" => ctx.tool_run_simulation(parse_args(args)?, cancel),
        "p2a_render_layout_summary" => ctx.tool_render_layout_summary(parse_args(args)?, cancel),
        "p2a_review_architecture" => ctx.tool_review_architecture(parse_args(args)?),
        "p2a_evaluate_guardrails" => ctx.tool_evaluate_guardrails(parse_args(args)?),
        "p2a_validate_iac" => ctx.tool_validate_iac(parse_args(args)?),
        "p2a_import_iac_preview" => ctx.tool_import_iac_preview(parse_args(args)?),
        "p2a_import_cloudformation_preview" => ctx.tool_import_cfn_preview(parse_args(args)?),
        "p2a_compare_sources" => ctx.tool_compare_sources(parse_args(args)?),
        "p2a_propose_diagram_to_iac" => ctx.tool_propose_diagram_to_iac(parse_args(args)?),
        "p2a_propose_iac_to_diagram" => ctx.tool_propose_iac_to_diagram(parse_args(args)?),
        "p2a_get_drift_report" => ctx.tool_get_drift_report(parse_args(args)?),
        "p2a_preview_finding_autofix" => {
            ctx.tool_preview_finding_autofix(parse_args(args)?, cancel)
        }
        "p2a_list_workspace_iac_files" => ctx.tool_list_workspace_iac_files(parse_args(args)?),
        "p2a_compare_workspace_drift" => ctx.tool_compare_workspace_drift(parse_args(args)?),
        unknown => return Err((-32601, format!("unknown MCP tool '{unknown}'"))),
    };
    Ok(res)
}
