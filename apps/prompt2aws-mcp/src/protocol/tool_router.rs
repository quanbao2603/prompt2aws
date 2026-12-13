//! Sync/async MCP method & tool call router (`dispatch` -> `handlers`).

use p2a_ai::AiProgressSink;
use p2a_ports::CancellationCheck;
use serde_json::{json, Value};

use crate::protocol::budget::{
    decode_cursor, finalize_tool_result_frame, format_pre_sanitized_rpc_reply,
    format_rpc_reply_value, format_tool_error_result, hash_filter_parts,
    paginate_tools_by_byte_budget, DEFAULT_LIST_PAGE_SIZE, MAX_LIST_PAGE_SIZE,
};
use crate::protocol::dispatch::{finish_active_request, QueuedWorkItem};
use crate::protocol::era::ProtocolEra;
use crate::protocol::prompts::{handle_prompts_get, handle_prompts_list};
use crate::protocol::resources::ResourceReadOutcome;
use crate::protocol::rpc_framing::{json_rpc_error_value, parse_args, ToolExecError};
use crate::protocol::subscriptions_wal::handle_subscription_control_rpc;
use crate::protocol::McpExecutionContext;
use crate::tools::{
    find_policy_visible_tool, registered_tools_for_policy, ToolExecutionPolicy,
    MCP_TOOL_SCHEMA_VERSION,
};

pub(crate) enum ToolReplyPayload {
    Json(Value),
    PrebuiltMultimodal(Value),
}

enum EitherErr {
    Proto((i32, String)),
    Tool(ToolExecError),
}

pub(crate) fn execute_work_sync(work: &QueuedWorkItem) -> Value {
    let reply = match work.method.as_str() {
        "tools/list" => wrap_pre_sanitized_rpc_reply(
            &work.req_id,
            handle_tools_list(&work.ctx, &work.req_id, work.protocol_era, &work.params),
        ),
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
            work.cancel_flag.as_ref(),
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
        "resources/subscribe"
        | "resources/unsubscribe"
        | "subscriptions/unsubscribe"
        | "subscriptions/cancel" => wrap_rpc_reply(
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
            "p2a_distill_spec" => match parse_args(args) {
                Ok(a) => {
                    work.ctx
                        .tool_distill_spec_async(a, work.cancel_flag.as_ref(), progress)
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
    wrap_tool_payload_reply(req_id, res.map(ToolReplyPayload::Json))
}

fn wrap_tool_payload_reply(req_id: &Value, res: Result<ToolReplyPayload, ToolExecError>) -> Value {
    match res {
        Ok(ToolReplyPayload::Json(payload)) => {
            let text = serde_json::to_string(&payload).unwrap_or_else(|_| payload.to_string());
            match finalize_tool_result_frame(req_id, false, text, payload) {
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

fn wrap_pre_sanitized_rpc_reply(req_id: &Value, res: Result<Value, (i32, String)>) -> Value {
    match res.and_then(|v| format_pre_sanitized_rpc_reply(req_id, v)) {
        Ok(v) => v,
        Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
    }
}

fn handle_tools_list(
    ctx: &McpExecutionContext,
    req_id: &Value,
    protocol_era: ProtocolEra,
    params: &Value,
) -> Result<Value, (i32, String)> {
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
    let include_mcp_apps_meta = ctx.mcp_apps_active_for_params(params);
    let prof_key: String = policy
        .allowed_profiles
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join(",");
    let ts_key: String = policy
        .allowed_toolsets
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join(",");
    let denied_key: String = policy
        .denied_tools
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join(",");
    let filter_hash = hash_filter_parts(&[
        "tools/list",
        protocol_era.as_str(),
        &prof_key,
        &ts_key,
        &denied_key,
        if include_mcp_apps_meta { "ui1" } else { "ui0" },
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

    let tools = registered_tools_for_policy(
        &policy,
        protocol_era.supports_output_schema(),
        include_mcp_apps_meta,
    );
    paginate_tools_by_byte_budget(
        req_id,
        &tools,
        offset,
        limit,
        &filter_hash,
        MCP_TOOL_SCHEMA_VERSION,
    )
}

fn prepare_tool_call(work: &QueuedWorkItem) -> Result<(&str, Value), EitherErr> {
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
    if work.cancel_flag.is_cancelled() {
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

fn execute_sync_tool_call(work: &QueuedWorkItem) -> Value {
    let (name, args) = match prepare_tool_call(work) {
        Ok(pair) => pair,
        Err(EitherErr::Proto((code, msg))) => {
            return json_rpc_error_value(work.req_id.clone(), code, &msg);
        }
        Err(EitherErr::Tool(err)) => return wrap_tool_reply(&work.req_id, Err(err)),
    };
    let cancel: &dyn CancellationCheck = work.cancel_flag.as_ref();
    if name == "p2a_render_preview_image" {
        let parsed = match parse_args(args) {
            Ok(a) => a,
            Err((code, msg)) => return json_rpc_error_value(work.req_id.clone(), code, &msg),
        };
        let res = work
            .ctx
            .tool_render_preview_image(parsed, &work.req_id, cancel);
        return wrap_tool_payload_reply(&work.req_id, res);
    }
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
        "p2a_propose_page_change" => ctx.tool_propose_page_change(parse_args(args)?),
        "p2a_duplicate_document" => ctx.tool_duplicate_document(parse_args(args)?),
        "p2a_search_catalog" => Ok(ctx.tool_search_catalog(parse_args(args)?)),
        "p2a_validate_architecture" => ctx.tool_validate_architecture(parse_args(args)?),
        "p2a_propose_topology_patch" => ctx.tool_propose_topology_patch(parse_args(args)?),
        "p2a_commit_proposal" => ctx.tool_commit_proposal(parse_args(args)?),
        "p2a_export_architecture" => ctx.tool_export_architecture(parse_args(args)?, cancel),
        "p2a_list_versions" => ctx.tool_list_versions(parse_args(args)?),
        "p2a_get_history_status" => ctx.tool_get_history_status(parse_args(args)?),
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
