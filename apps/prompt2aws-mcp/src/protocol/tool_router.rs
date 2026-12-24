//! Sync/async MCP method & tool call router (`dispatch` -> `handlers`).

use p2a_ai::AiProgressSink;
use serde_json::{json, Value};

use crate::budget::{
    decode_cursor, finalize_tool_result_frame_for_era, format_pre_sanitized_rpc_reply,
    format_rpc_reply_value, format_tool_error_result_for_era, format_tools_list_reply_line,
    hash_filter_parts, paginate_cached_tools_by_byte_budget, DEFAULT_LIST_PAGE_SIZE,
    MAX_LIST_PAGE_SIZE,
};
use crate::era::ProtocolEra;
use crate::handlers::{dispatch_async_tool, dispatch_sync_tool, McpAsyncCall, McpSyncCall};
use crate::progress::McpCancelSignal;
use crate::protocol::completions::handle_completion_complete;
use crate::protocol::logging::refresh_workspace_policy_logged_ctx;
use crate::protocol::prompts::{handle_prompts_get, handle_prompts_list};
use crate::protocol::resources::{
    handle_resources_list, handle_resources_read, handle_resources_read_with_preview_permit,
    handle_resources_templates_list, ResourceReadOutcome,
};
use crate::rpc_framing::{json_rpc_error_value, ToolExecError, ToolReplyPayload};
use crate::state::McpExecutionContext;
use crate::tools::{
    find_policy_visible_tool_entry, policy_visible_tool_json_strs, policy_visible_tool_values,
    McpToolEntry, MCP_TOOL_SCHEMA_VERSION,
};

#[derive(Debug)]
pub(crate) struct QueuedWorkItem {
    pub req_id: Value,
    pub req_key: String,
    pub method: String,
    pub params: Value,
    pub protocol_era: ProtocolEra,
    pub cancel_signal: McpCancelSignal,
    pub progress_token: Option<Value>,
    pub ctx: McpExecutionContext,
}

pub(crate) enum EitherErr {
    Proto((i32, String)),
    Tool(ToolExecError),
}

pub(crate) fn execute_work_sync_line(work: &QueuedWorkItem) -> String {
    if work.method == "tools/list" {
        refresh_workspace_policy_logged_ctx(&work.ctx);
        let line = match handle_tools_list_line(
            &work.ctx,
            &work.req_id,
            work.protocol_era,
            &work.params,
        ) {
            Ok(s) => s,
            Err((code, msg)) => json_rpc_error_value(work.req_id.clone(), code, &msg).to_string(),
        };
        work.ctx.finish_active_request(&work.req_key);
        return line;
    }
    execute_work_sync(work).to_string()
}

pub(crate) fn execute_work_sync(work: &QueuedWorkItem) -> Value {
    refresh_workspace_policy_logged_ctx(&work.ctx);
    let reply = match work.method.as_str() {
        "tools/list" => {
            match handle_tools_list(&work.ctx, &work.req_id, work.protocol_era, &work.params) {
                Ok(v) => json!({ "jsonrpc": "2.0", "id": work.req_id, "result": v }),
                Err((code, msg)) => json_rpc_error_value(work.req_id.clone(), code, &msg),
            }
        }
        "resources/list" => {
            wrap_rpc_reply(&work.req_id, handle_resources_list(&work.ctx, &work.params))
        }
        "resources/templates/list" => wrap_rpc_reply(
            &work.req_id,
            handle_resources_templates_list(&work.ctx, &work.params),
        ),
        "resources/read" => match handle_resources_read(
            &work.ctx,
            &work.params,
            &work.req_id,
            work.cancel_signal.as_check(),
        ) {
            Ok(ResourceReadOutcome::Json(v)) => wrap_rpc_reply(&work.req_id, Ok(v)),
            Ok(ResourceReadOutcome::PrebuiltBinary(v)) => {
                wrap_pre_sanitized_rpc_reply(&work.req_id, Ok(v))
            }
            Err(e) => wrap_rpc_reply(&work.req_id, Err(e)),
        },
        "prompts/list" => {
            let policy = work.ctx.effective_policy();
            wrap_rpc_reply(&work.req_id, handle_prompts_list(&work.params, &policy))
        }
        "prompts/get" => {
            let policy = work.ctx.effective_policy();
            wrap_rpc_reply(&work.req_id, handle_prompts_get(&work.params, &policy))
        }
        "completion/complete" => {
            let policy = work.ctx.effective_policy();
            wrap_rpc_reply(
                &work.req_id,
                handle_completion_complete(&work.ctx, &work.params, &policy),
            )
        }
        "resources/subscribe" | "resources/unsubscribe" => json_rpc_error_value(
            work.req_id.clone(),
            -32601,
            "resources/subscribe is handled only at the session control layer",
        ),
        "subscriptions/listen" => {
            let msg = if work.protocol_era != ProtocolEra::Modern20260728 {
                "subscriptions/listen requires modern 2026-07-28 protocol era"
            } else {
                "subscriptions/listen requires async streaming MCP transport"
            };
            json_rpc_error_value(work.req_id.clone(), -32601, msg)
        }
        "tools/call" => execute_sync_tool_call(work),
        other => json_rpc_error_value(
            work.req_id.clone(),
            -32601,
            &format!("Method not found: '{other}'"),
        ),
    };
    work.ctx.finish_active_request(&work.req_key);
    reply
}

pub(crate) async fn execute_work_async(
    work: &QueuedWorkItem,
    progress: &dyn AiProgressSink,
) -> Value {
    refresh_workspace_policy_logged_ctx(&work.ctx);
    if work.method == "resources/read" {
        let res = match work.ctx.acquire_preview_permit(&work.cancel_signal).await {
            Ok(permit) => {
                let ctx = work.ctx.clone();
                let params = work.params.clone();
                let req_id = work.req_id.clone();
                let cancel = work.cancel_signal.clone();
                match tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    handle_resources_read_with_preview_permit(
                        &ctx,
                        &params,
                        &req_id,
                        cancel.as_check(),
                    )
                })
                .await
                {
                    Ok(r) => r,
                    Err(_) => Err((-32603, "internal MCP preview worker join error".to_string())),
                }
            }
            Err(err) => Err(err.into_rpc_pair()),
        };
        work.ctx.finish_active_request(&work.req_key);
        return match res {
            Ok(ResourceReadOutcome::Json(v)) => wrap_rpc_reply(&work.req_id, Ok(v)),
            Ok(ResourceReadOutcome::PrebuiltBinary(v)) => {
                wrap_pre_sanitized_rpc_reply(&work.req_id, Ok(v))
            }
            Err(e) => wrap_rpc_reply(&work.req_id, Err(e)),
        };
    }

    let payload_res: Result<ToolReplyPayload, ToolExecError> = match prepare_tool_call(work) {
        Ok((entry, args)) => {
            if !entry.is_async {
                Err(ToolExecError::internal(
                    "INTERNAL_DISPATCH",
                    "non-async tool routed to async worker",
                ))
            } else {
                dispatch_async_tool(McpAsyncCall {
                    ctx: &work.ctx,
                    tool_name: entry.name,
                    req_id: &work.req_id,
                    protocol_era: work.protocol_era,
                    args,
                    cancel: &work.cancel_signal,
                    progress,
                })
                .await
            }
        }
        Err(EitherErr::Proto((code, msg))) => {
            work.ctx.finish_active_request(&work.req_key);
            return json_rpc_error_value(work.req_id.clone(), code, &msg);
        }
        Err(EitherErr::Tool(err)) => Err(err),
    };

    work.ctx.finish_active_request(&work.req_key);
    wrap_tool_payload_reply_for_era(&work.req_id, work.protocol_era, payload_res)
}

pub(crate) fn wrap_tool_reply_for_era(
    req_id: &Value,
    era: ProtocolEra,
    res: Result<Value, ToolExecError>,
) -> Value {
    wrap_tool_payload_reply_for_era(req_id, era, res.map(ToolReplyPayload::Json))
}

pub(crate) fn wrap_tool_payload_reply_for_era(
    req_id: &Value,
    era: ProtocolEra,
    res: Result<ToolReplyPayload, ToolExecError>,
) -> Value {
    match res {
        Ok(ToolReplyPayload::Json(payload)) => {
            match finalize_tool_result_frame_for_era(req_id, era, false, None, payload) {
                Ok(val) => json!({ "jsonrpc": "2.0", "id": req_id, "result": val }),
                Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
            }
        }
        Ok(ToolReplyPayload::PrebuiltMultimodal(result_val)) => {
            json!({ "jsonrpc": "2.0", "id": req_id, "result": result_val })
        }
        Err(tool_err) => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": format_tool_error_result_for_era(req_id, era, tool_err)
        }),
    }
}

fn wrap_rpc_reply(req_id: &Value, res: Result<Value, (i32, String)>) -> Value {
    match res.and_then(|v| format_rpc_reply_value(req_id, v)) {
        Ok(v) => v,
        Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
    }
}

fn wrap_pre_sanitized_rpc_reply(req_id: &Value, res: Result<Value, (i32, String)>) -> Value {
    match res.and_then(|v| format_pre_sanitized_rpc_reply(req_id, v)) {
        Ok(v) => v,
        Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
    }
}

struct ToolsListRequest {
    offset: usize,
    limit: usize,
    filter_hash: String,
    policy: p2a_application::EffectiveMcpPolicy,
    include_mcp_apps_meta: bool,
    include_antigravity_aux_pane: bool,
}

fn parse_tools_list_request(
    ctx: &McpExecutionContext,
    protocol_era: ProtocolEra,
    params: &Value,
) -> Result<ToolsListRequest, (i32, String)> {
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
    let policy = ctx.effective_policy();
    let include_mcp_apps_meta = ctx.mcp_apps_active_for_era(protocol_era, params);
    let include_antigravity_aux_pane = ctx.antigravity_ui_active_for_era(protocol_era, params);
    let join_set =
        |s: &std::collections::BTreeSet<String>| s.iter().cloned().collect::<Vec<_>>().join(",");
    let filter_hash = hash_filter_parts(&[
        "tools/list",
        protocol_era.as_str(),
        &join_set(&policy.allowed_profiles),
        &join_set(&policy.allowed_toolsets),
        &join_set(&policy.denied_tools),
        if include_mcp_apps_meta { "ui1" } else { "ui0" },
        if include_antigravity_aux_pane {
            "agy1"
        } else {
            "agy0"
        },
        &limit.to_string(),
    ]);
    let offset = match params.get("cursor") {
        Some(v) => {
            let cursor_str = v
                .as_str()
                .ok_or_else(|| (-32602, "invalid 'cursor': expected string".to_string()))?;
            decode_cursor(cursor_str, "tools/list", &filter_hash)?
        }
        None => 0,
    };
    Ok(ToolsListRequest {
        offset,
        limit,
        filter_hash,
        policy,
        include_mcp_apps_meta,
        include_antigravity_aux_pane,
    })
}

fn handle_tools_list_line(
    ctx: &McpExecutionContext,
    req_id: &Value,
    protocol_era: ProtocolEra,
    params: &Value,
) -> Result<String, (i32, String)> {
    let req = parse_tools_list_request(ctx, protocol_era, params)?;
    let tools = policy_visible_tool_json_strs(
        &req.policy,
        protocol_era.supports_output_schema(),
        req.include_mcp_apps_meta,
        req.include_antigravity_aux_pane,
    );
    format_tools_list_reply_line(
        req_id,
        &tools,
        req.offset,
        req.limit,
        &req.filter_hash,
        MCP_TOOL_SCHEMA_VERSION,
    )
}

fn handle_tools_list(
    ctx: &McpExecutionContext,
    req_id: &Value,
    protocol_era: ProtocolEra,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let req = parse_tools_list_request(ctx, protocol_era, params)?;
    let tools = policy_visible_tool_values(
        &req.policy,
        protocol_era.supports_output_schema(),
        req.include_mcp_apps_meta,
        req.include_antigravity_aux_pane,
    );
    paginate_cached_tools_by_byte_budget(
        req_id,
        &tools,
        req.offset,
        req.limit,
        &req.filter_hash,
        MCP_TOOL_SCHEMA_VERSION,
    )
}

pub(crate) fn prepare_tool_call(
    work: &QueuedWorkItem,
) -> Result<(&'static McpToolEntry, Value), EitherErr> {
    let name = work
        .params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| EitherErr::Proto((-32602, "missing tool 'name'".to_string())))?;
    let policy = work.ctx.effective_policy();

    let Some(tool_entry) = find_policy_visible_tool_entry(name, &policy) else {
        return Err(EitherErr::Proto((
            -32601,
            format!("unknown or disabled MCP tool '{name}'"),
        )));
    };
    if work.cancel_signal.is_cancelled() {
        return Err(EitherErr::Tool(ToolExecError::cancelled()));
    }
    if !policy.is_tool_callable_in(name, work.ctx.tool_catalog())
        || (policy.read_only && tool_entry.mutates_workspace)
    {
        return Err(EitherErr::Tool(ToolExecError::read_only(name)));
    }
    let args = work
        .params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    Ok((tool_entry, args))
}

pub(crate) fn execute_sync_tool_call(work: &QueuedWorkItem) -> Value {
    let (entry, args) = match prepare_tool_call(work) {
        Ok(pair) => pair,
        Err(EitherErr::Proto((code, msg))) => {
            return json_rpc_error_value(work.req_id.clone(), code, &msg);
        }
        Err(EitherErr::Tool(err)) => {
            return wrap_tool_reply_for_era(&work.req_id, work.protocol_era, Err(err));
        }
    };
    if entry.is_async {
        let err = ToolExecError::internal("INTERNAL_DISPATCH", "async tool routed to sync worker");
        return wrap_tool_reply_for_era(&work.req_id, work.protocol_era, Err(err));
    }
    let res = dispatch_sync_tool(McpSyncCall {
        ctx: &work.ctx,
        tool_name: entry.name,
        args,
        cancel: work.cancel_signal.as_check(),
    });
    wrap_tool_reply_for_era(&work.req_id, work.protocol_era, res)
}
