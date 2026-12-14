//! Sync/async MCP method & tool call router (`dispatch` -> `handlers`).

use p2a_ai::AiProgressSink;
use serde_json::{json, Value};

use crate::handlers::visual_preview::acquire_preview_permit_async;
use crate::protocol::budget::{
    decode_cursor, finalize_tool_result_frame_for_era, format_pre_sanitized_rpc_reply,
    format_rpc_reply_value, format_tool_error_result_for_era, format_tools_list_reply_line,
    hash_filter_parts, paginate_cached_tools_by_byte_budget, DEFAULT_LIST_PAGE_SIZE,
    MAX_LIST_PAGE_SIZE,
};
use crate::protocol::dispatch::{finish_active_request, QueuedWorkItem};
use crate::protocol::era::ProtocolEra;
use crate::protocol::prompts::{handle_prompts_get, handle_prompts_list};
use crate::protocol::resources::ResourceReadOutcome;
use crate::protocol::rpc_framing::{json_rpc_error_value, ToolExecError};
use crate::protocol::subscriptions_wal::handle_subscription_control_rpc;
use crate::protocol::tool_router_sync::{execute_sync_tool_call, parse_tool_args};
use crate::protocol::McpExecutionContext;
use crate::tools::{
    find_policy_visible_tool, policy_visible_tool_json_strs, policy_visible_tool_values,
    ToolExecutionPolicy, MCP_TOOL_SCHEMA_VERSION,
};

pub(crate) enum ToolReplyPayload {
    Json(Value),
    PrebuiltMultimodal(Value),
}

pub(crate) enum EitherErr {
    Proto((i32, String)),
    Tool(ToolExecError),
}

pub(crate) fn execute_work_sync_line(work: &QueuedWorkItem) -> String {
    if work.method == "tools/list" {
        work.ctx.shared.refresh_workspace_policy();
        let line = match handle_tools_list_line(
            &work.ctx,
            &work.req_id,
            work.protocol_era,
            &work.params,
        ) {
            Ok(s) => s,
            Err((code, msg)) => json_rpc_error_value(work.req_id.clone(), code, &msg).to_string(),
        };
        finish_active_request(&work.ctx.shared, &work.req_key);
        return line;
    }
    execute_work_sync(work).to_string()
}

pub(crate) fn execute_work_sync(work: &QueuedWorkItem) -> Value {
    work.ctx.shared.refresh_workspace_policy();
    let reply = match work.method.as_str() {
        "tools/list" => {
            match handle_tools_list(&work.ctx, &work.req_id, work.protocol_era, &work.params) {
                Ok(v) => json!({ "jsonrpc": "2.0", "id": work.req_id, "result": v }),
                Err((code, msg)) => json_rpc_error_value(work.req_id.clone(), code, &msg),
            }
        }
        "resources/list" => {
            wrap_rpc_reply(&work.req_id, work.ctx.handle_resources_list(&work.params))
        }
        "resources/templates/list" => wrap_rpc_reply(
            &work.req_id,
            work.ctx.handle_resources_templates_list(&work.params),
        ),
        "resources/read" => match work.ctx.handle_resources_read(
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
                work.ctx.handle_completion_complete(&work.params, &policy),
            )
        }
        "resources/subscribe" | "resources/unsubscribe" => wrap_rpc_reply(
            &work.req_id,
            handle_subscription_control_rpc(
                &work.ctx.shared,
                "stdio",
                work.protocol_era,
                work.method.as_str(),
                &work.params,
            ),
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
    finish_active_request(&work.ctx.shared, &work.req_key);
    reply
}

pub(crate) async fn execute_work_async(
    work: &QueuedWorkItem,
    progress: &dyn AiProgressSink,
) -> Value {
    work.ctx.shared.refresh_workspace_policy();
    if work.method == "resources/read" {
        let res = match acquire_preview_permit_async(&work.ctx.shared, &work.cancel_signal).await {
            Ok(permit) => {
                let ctx = work.ctx.clone();
                let params = work.params.clone();
                let req_id = work.req_id.clone();
                let cancel = work.cancel_signal.clone();
                match tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    ctx.handle_resources_read_with_preview_permit(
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
        finish_active_request(&work.ctx.shared, &work.req_key);
        return match res {
            Ok(ResourceReadOutcome::Json(v)) => wrap_rpc_reply(&work.req_id, Ok(v)),
            Ok(ResourceReadOutcome::PrebuiltBinary(v)) => {
                wrap_pre_sanitized_rpc_reply(&work.req_id, Ok(v))
            }
            Err(e) => wrap_rpc_reply(&work.req_id, Err(e)),
        };
    }

    let payload_res: Result<ToolReplyPayload, ToolExecError> = match prepare_tool_call(work) {
        Ok((name, args)) if name == "p2a_render_preview_image" => {
            match parse_tool_args(name, args) {
                Ok(parsed) => {
                    match acquire_preview_permit_async(&work.ctx.shared, &work.cancel_signal).await
                    {
                        Ok(permit) => {
                            let ctx = work.ctx.clone();
                            let req_id = work.req_id.clone();
                            let era = work.protocol_era;
                            let cancel = work.cancel_signal.clone();
                            match tokio::task::spawn_blocking(move || {
                                let _permit = permit;
                                ctx.tool_render_preview_image_with_permit(
                                    parsed,
                                    &req_id,
                                    era,
                                    cancel.as_check(),
                                )
                            })
                            .await
                            {
                                Ok(r) => r,
                                Err(_) => Err(ToolExecError::internal(
                                    "INTERNAL_WORKER_ERROR",
                                    "internal MCP preview worker join error",
                                )),
                            }
                        }
                        Err(err) => Err(err),
                    }
                }
                Err(err) => Err(err),
            }
        }
        Ok((name, args)) => {
            let json_res = match name {
                "p2a_generate_architecture_preview" => match parse_tool_args(name, args) {
                    Ok(a) => {
                        work.ctx
                            .tool_generate_architecture_preview_async(
                                a,
                                work.cancel_signal.as_check(),
                                progress,
                            )
                            .await
                    }
                    Err(err) => Err(err),
                },
                "p2a_discover_preview" => match parse_tool_args(name, args) {
                    Ok(a) => {
                        work.ctx
                            .tool_discover_preview_async(a, work.cancel_signal.as_check())
                            .await
                    }
                    Err(err) => Err(err),
                },
                "p2a_ask_architecture" => match parse_tool_args(name, args) {
                    Ok(a) => {
                        work.ctx
                            .tool_ask_architecture_async(a, work.cancel_signal.as_check(), progress)
                            .await
                    }
                    Err(err) => Err(err),
                },
                "p2a_propose_ai_edit" => match parse_tool_args(name, args) {
                    Ok(a) => {
                        work.ctx
                            .tool_propose_ai_edit_async(a, work.cancel_signal.as_check(), progress)
                            .await
                    }
                    Err(err) => Err(err),
                },
                "p2a_distill_spec" => match parse_tool_args(name, args) {
                    Ok(a) => {
                        work.ctx
                            .tool_distill_spec_async(a, work.cancel_signal.as_check(), progress)
                            .await
                    }
                    Err(err) => Err(err),
                },
                _ => Err(ToolExecError::internal(
                    "INTERNAL_DISPATCH",
                    "non-async tool routed to async worker",
                )),
            };
            json_res.map(ToolReplyPayload::Json)
        }
        Err(EitherErr::Proto((code, msg))) => {
            finish_active_request(&work.ctx.shared, &work.req_key);
            return json_rpc_error_value(work.req_id.clone(), code, &msg);
        }
        Err(EitherErr::Tool(err)) => Err(err),
    };

    finish_active_request(&work.ctx.shared, &work.req_key);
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

pub(crate) fn prepare_tool_call(work: &QueuedWorkItem) -> Result<(&str, Value), EitherErr> {
    let name = work
        .params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| EitherErr::Proto((-32602, "missing tool 'name'".to_string())))?;
    let policy = work.ctx.effective_policy();

    let Some(tool_entry) = find_policy_visible_tool(name, &policy) else {
        return Err(EitherErr::Proto((
            -32601,
            format!("unknown or disabled MCP tool '{name}'"),
        )));
    };
    if work.cancel_signal.is_cancelled() {
        return Err(EitherErr::Tool(ToolExecError::cancelled()));
    }
    if !policy.is_tool_callable(name)
        || (policy.read_only && tool_entry.policy == ToolExecutionPolicy::MutatesWorkspaceOrDb)
    {
        return Err(EitherErr::Tool(ToolExecError::read_only(name)));
    }
    let args = work
        .params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    Ok((name, args))
}
