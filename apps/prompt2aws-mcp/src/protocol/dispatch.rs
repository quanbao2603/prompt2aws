//! Shared JSON-RPC 2.0 request/batch classifier, dual-era MCP state machine, and tool router (`MCP-2` / `M2-3`).

use std::sync::Arc;

use p2a_ai::NoopProgressSink;
use p2a_ports::ApprovalActor;
use serde_json::{json, Value};

use crate::protocol::budget::MAX_RESPONSE_BYTES;
use crate::protocol::era::{
    extract_modern_client_name, handle_legacy_initialize, handle_server_discover,
    resolve_request_era, ProtocolEra,
};
use crate::protocol::logging::apply_logging_set_level;
use crate::protocol::rpc_framing::{is_valid_request_id, json_rpc_error, json_rpc_error_value};
use crate::protocol::tool_router::{
    execute_work_async, execute_work_sync, wrap_tool_reply_for_era,
};
use crate::protocol::{
    McpCancelSignal, McpExecutionContext, McpSession, McpSharedState, SessionLifecycleState,
};

/// Maximum JSON-RPC 2.0 request objects accepted in a single batch array.
pub const MAX_BATCH_ITEMS: usize = 16;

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

pub(crate) enum ClassifiedRpcItem {
    Notification,
    ImmediateReply(Value),
    Work(QueuedWorkItem),
}

pub(crate) fn extract_progress_token(params: &Value) -> Option<Value> {
    let tok = params.get("_meta")?.get("progressToken")?;
    if is_valid_request_id(tok) {
        Some(tok.clone())
    } else {
        None
    }
}

pub(crate) fn is_async_rpc_call(method: &str, params: &Value) -> bool {
    if method == "resources/read" {
        return params.get("uri").and_then(Value::as_str).is_some_and(|u| {
            let base = u.split_once('?').map_or(u, |(b, _)| b);
            base.ends_with("/preview.png")
        });
    }
    if method != "tools/call" {
        return false;
    }
    params
        .get("name")
        .and_then(Value::as_str)
        .and_then(crate::tools::find_tool_entry)
        .is_some_and(|entry| entry.is_async)
}

pub(crate) fn is_async_work(item: &QueuedWorkItem) -> bool {
    is_async_rpc_call(&item.method, &item.params)
}

pub(crate) fn finish_active_request(shared: &McpSharedState, req_key: &str) {
    shared.progress().finish_active_request(req_key);
}

pub(crate) fn classify_rpc_item(
    shared: &Arc<McpSharedState>,
    parsed: Value,
    in_batch: bool,
) -> ClassifiedRpcItem {
    let Some(obj) = parsed.as_object() else {
        return ClassifiedRpcItem::ImmediateReply(json_rpc_error_value(
            Value::Null,
            -32600,
            "invalid JSON-RPC 2.0 request item: expected object",
        ));
    };

    let raw_id = obj.get("id");
    let reply_id = raw_id
        .filter(|id| is_valid_request_id(id))
        .cloned()
        .unwrap_or(Value::Null);

    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return ClassifiedRpcItem::ImmediateReply(json_rpc_error_value(
            reply_id,
            -32600,
            "invalid JSON-RPC version; expected '2.0'",
        ));
    }

    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return ClassifiedRpcItem::ImmediateReply(json_rpc_error_value(
            reply_id,
            -32600,
            "missing or invalid JSON-RPC 'method'",
        ));
    };
    if method.is_empty() {
        return ClassifiedRpcItem::ImmediateReply(json_rpc_error_value(
            reply_id,
            -32600,
            "JSON-RPC 'method' must not be empty",
        ));
    }
    if in_batch && matches!(method, "initialize" | "subscriptions/listen") {
        return ClassifiedRpcItem::ImmediateReply(json_rpc_error_value(
            reply_id,
            -32600,
            &format!("{method} is not allowed inside a JSON-RPC batch"),
        ));
    }

    let params = match obj.get("params") {
        None => json!({}),
        Some(v) if v.is_object() || v.is_array() => v.clone(),
        Some(_) => {
            if raw_id.is_none() {
                return ClassifiedRpcItem::Notification;
            }
            return ClassifiedRpcItem::ImmediateReply(json_rpc_error_value(
                reply_id,
                -32602,
                "invalid JSON-RPC 'params': expected object or array",
            ));
        }
    };

    let Some(id_val) = raw_id else {
        handle_notification(shared, method, &params);
        return ClassifiedRpcItem::Notification;
    };

    if !is_valid_request_id(id_val) {
        return ClassifiedRpcItem::ImmediateReply(json_rpc_error_value(
            Value::Null,
            -32600,
            "invalid JSON-RPC request 'id': expected string or integer",
        ));
    }
    let req_id = id_val.clone();

    let protocol_era = match handle_control_or_era(shared, &req_id, method, &params) {
        Ok(era) => era,
        Err(imm) => return ClassifiedRpcItem::ImmediateReply(imm),
    };

    let req_key = crate::protocol::rpc_framing::request_id_key(&req_id);
    let cancel_signal = McpCancelSignal::new();
    if shared.progress().remove_pre_cancelled(&req_key) {
        cancel_signal.cancel();
    }
    match shared
        .progress()
        .register_active_request(req_key.clone(), cancel_signal.clone())
    {
        Ok(true) => {}
        Ok(false) => {
            return ClassifiedRpcItem::ImmediateReply(json_rpc_error_value(
                req_id,
                -32600,
                "duplicate active JSON-RPC request id",
            ));
        }
        Err(()) => {
            return ClassifiedRpcItem::ImmediateReply(json_rpc_error_value(
                req_id,
                -32603,
                "internal active-request lock error",
            ));
        }
    }

    let progress_token = extract_progress_token(&params);
    let mut ctx = shared.exec_ctx();
    if protocol_era == ProtocolEra::Modern20260728 {
        if let Some(modern_client) = extract_modern_client_name(&params) {
            ctx.actor = ApprovalActor::McpAgent {
                client: modern_client,
            };
        }
    }
    ClassifiedRpcItem::Work(QueuedWorkItem {
        req_id,
        req_key,
        method: method.to_string(),
        params,
        protocol_era,
        cancel_signal,
        progress_token,
        ctx,
    })
}

fn handle_notification(shared: &McpSharedState, method: &str, params: &Value) {
    if method == "notifications/cancelled" {
        if let Some(req_id_val) = params.get("requestId") {
            if is_valid_request_id(req_id_val) {
                shared.cancel_request(req_id_val);
            }
        }
        return;
    }
    if method == "notifications/initialized" {
        shared.policy().set_lifecycle_ready_if_initializing();
    }
}

fn handle_control_or_era(
    shared: &McpSharedState,
    req_id: &Value,
    method: &str,
    params: &Value,
) -> Result<ProtocolEra, Value> {
    enum ControlDispatchOutcome {
        Reply(Value),
        Era(ProtocolEra),
        Shutdown,
    }
    let Some(outcome) = shared.policy().with_control_mut(|ctrl| {
        if ctrl.lifecycle == SessionLifecycleState::Closing {
            return ControlDispatchOutcome::Reply(json_rpc_error_value(
                req_id.clone(),
                -32600,
                "MCP session has already shut down",
            ));
        }
        match method {
            "server/discover" => {
                ControlDispatchOutcome::Reply(handle_server_discover(ctrl, req_id, params))
            }
            "initialize" => {
                ControlDispatchOutcome::Reply(handle_legacy_initialize(ctrl, req_id, params))
            }
            "ping" => ControlDispatchOutcome::Reply(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": { "status": "ok" }
            })),
            "shutdown" => {
                ctrl.lifecycle = SessionLifecycleState::Closing;
                ControlDispatchOutcome::Shutdown
            }
            "logging/setLevel" => {
                if let Err(err) = resolve_request_era(ctrl, req_id, params) {
                    return ControlDispatchOutcome::Reply(err);
                }
                ControlDispatchOutcome::Reply(match apply_logging_set_level(ctrl, params) {
                    Ok(val) => json!({ "jsonrpc": "2.0", "id": req_id, "result": val }),
                    Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
                })
            }
            _ => match resolve_request_era(ctrl, req_id, params) {
                Ok(era) => ControlDispatchOutcome::Era(era),
                Err(err) => ControlDispatchOutcome::Reply(err),
            },
        }
    }) else {
        return Err(json_rpc_error_value(
            req_id.clone(),
            -32603,
            "internal session control lock error",
        ));
    };

    match outcome {
        ControlDispatchOutcome::Era(era) => Ok(era),
        ControlDispatchOutcome::Reply(v) => Err(v),
        ControlDispatchOutcome::Shutdown => {
            shared.cancel_all_active();
            shared.subscriptions().begin_shutdown();
            Err(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": { "status": "shutdown" }
            }))
        }
    }
}

impl McpSession {
    /// Synchronous JSON-RPC 2.0 line processor delegating to the shared classifier/router for unit tests.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                return Some(json_rpc_error(
                    Value::Null,
                    -32700,
                    &format!("Parse error: {err}"),
                ));
            }
        };

        match parsed {
            Value::Array(items) => {
                if items.is_empty() || items.len() > MAX_BATCH_ITEMS {
                    return Some(json_rpc_error(
                        Value::Null,
                        -32600,
                        &format!("invalid JSON-RPC batch: expected 1..={MAX_BATCH_ITEMS} items"),
                    ));
                }
                let mut replies = Vec::new();
                for item in items {
                    if let Some(reply) = self.run_classified_sync(item, true) {
                        replies.push(reply);
                    }
                }
                if replies.is_empty() {
                    return None;
                }
                let serialized = Value::Array(replies).to_string();
                if serialized.len() > MAX_RESPONSE_BYTES {
                    Some(json_rpc_error(
                        Value::Null,
                        -32000,
                        "MCP batch response exceeded bounded byte limit",
                    ))
                } else {
                    Some(serialized)
                }
            }
            Value::Object(_) => self.run_classified_sync(parsed, false).map(|v| {
                let s = v.to_string();
                if s.len() > MAX_RESPONSE_BYTES {
                    json_rpc_error(
                        Value::Null,
                        -32000,
                        "MCP response exceeded bounded byte limit",
                    )
                } else {
                    s
                }
            }),
            _ => Some(json_rpc_error(
                Value::Null,
                -32600,
                "invalid JSON-RPC 2.0 request: expected object or batch array",
            )),
        }
    }

    fn run_classified_sync(&mut self, parsed: Value, in_batch: bool) -> Option<Value> {
        match classify_rpc_item(&self.shared, parsed, in_batch) {
            ClassifiedRpcItem::Notification => None,
            ClassifiedRpcItem::ImmediateReply(v) => Some(v),
            ClassifiedRpcItem::Work(work) => {
                if is_async_work(&work) {
                    let req_id = work.req_id.clone();
                    let req_key = work.req_key.clone();
                    let era = work.protocol_era;
                    let handle = match self.resolve_runtime_handle() {
                        Ok(h) => h,
                        Err(err) => {
                            finish_active_request(&self.shared, &req_key);
                            return Some(wrap_tool_reply_for_era(&req_id, era, Err(err)));
                        }
                    };
                    if tokio::runtime::Handle::try_current().is_ok() {
                        let out = std::thread::scope(|s| {
                            s.spawn(move || {
                                handle.block_on(execute_work_async(&work, &NoopProgressSink))
                            })
                            .join()
                            .unwrap_or_else(|_| {
                                json_rpc_error_value(
                                    req_id,
                                    -32603,
                                    "internal MCP async dispatch join error",
                                )
                            })
                        });
                        Some(out)
                    } else {
                        Some(handle.block_on(execute_work_async(&work, &NoopProgressSink)))
                    }
                } else {
                    Some(execute_work_sync(&work))
                }
            }
        }
    }
}
