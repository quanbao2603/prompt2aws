//! Shared JSON-RPC 2.0 request/batch classifier, MCP `2025-03-26` state machine, and tool router (`MCP-2`).

use std::sync::Arc;

use p2a_ai::NoopProgressSink;
use p2a_ports::AtomicCancelFlag;
use serde_json::{json, Value};

use crate::protocol::budget::{format_rpc_reply_value, MAX_RESPONSE_BYTES};
use crate::protocol::logging::apply_logging_set_level;
use crate::protocol::rpc_framing::{is_valid_request_id, json_rpc_error, json_rpc_error_value};
use crate::protocol::tool_router::{execute_work_async, execute_work_sync, wrap_tool_reply};
use crate::protocol::{
    McpExecutionContext, McpSession, McpSharedState, SessionLifecycleState, MCP_PROTOCOL_VERSION,
};

/// Maximum JSON-RPC 2.0 request objects accepted in a single batch array.
pub const MAX_BATCH_ITEMS: usize = 16;

#[derive(Debug)]
pub(crate) struct QueuedWorkItem {
    pub req_id: Value,
    pub req_key: String,
    pub method: String,
    pub params: Value,
    pub cancel_flag: Arc<AtomicCancelFlag>,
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

pub(crate) fn is_async_work(item: &QueuedWorkItem) -> bool {
    if item.method != "tools/call" {
        return false;
    }
    matches!(
        item.params.get("name").and_then(Value::as_str),
        Some(
            "p2a_generate_architecture_preview"
                | "p2a_discover_preview"
                | "p2a_ask_architecture"
                | "p2a_propose_ai_edit"
        )
    )
}

pub(crate) fn finish_active_request(shared: &McpSharedState, req_key: &str) {
    if let Ok(mut active) = shared.active_cancellations.lock() {
        active.remove(req_key);
    }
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
    if in_batch && method == "initialize" {
        return ClassifiedRpcItem::ImmediateReply(json_rpc_error_value(
            reply_id,
            -32600,
            "initialize is not allowed inside a JSON-RPC batch",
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

    if let Some(imm) = handle_control_method(shared, &req_id, method, &params) {
        return ClassifiedRpcItem::ImmediateReply(imm);
    }

    let req_key = crate::protocol::rpc_framing::request_id_key(&req_id);
    let cancel_flag = Arc::new(AtomicCancelFlag::new());
    if shared.remove_pre_cancelled(&req_key) {
        cancel_flag.cancel();
    }
    {
        let Ok(mut active) = shared.active_cancellations.lock() else {
            return ClassifiedRpcItem::ImmediateReply(json_rpc_error_value(
                req_id,
                -32603,
                "internal active-request lock error",
            ));
        };
        if active.contains_key(&req_key) {
            return ClassifiedRpcItem::ImmediateReply(json_rpc_error_value(
                req_id,
                -32600,
                "duplicate active JSON-RPC request id",
            ));
        }
        active.insert(req_key.clone(), Arc::clone(&cancel_flag));
    }

    let progress_token = extract_progress_token(&params);
    ClassifiedRpcItem::Work(QueuedWorkItem {
        req_id,
        req_key,
        method: method.to_string(),
        params,
        cancel_flag,
        progress_token,
        ctx: shared.exec_ctx(),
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
        if let Ok(mut ctrl) = shared.control.lock() {
            if ctrl.lifecycle == SessionLifecycleState::Initializing {
                ctrl.lifecycle = SessionLifecycleState::Ready;
            }
        }
    }
}

fn handle_control_method(
    shared: &McpSharedState,
    req_id: &Value,
    method: &str,
    params: &Value,
) -> Option<Value> {
    let Ok(mut ctrl) = shared.control.lock() else {
        return Some(json_rpc_error_value(
            req_id.clone(),
            -32603,
            "internal session control lock error",
        ));
    };
    if ctrl.lifecycle == SessionLifecycleState::Closing {
        return Some(json_rpc_error_value(
            req_id.clone(),
            -32600,
            "MCP session has already shut down",
        ));
    }

    match method {
        "initialize" => {
            if ctrl.lifecycle != SessionLifecycleState::Uninitialized {
                return Some(json_rpc_error_value(
                    req_id.clone(),
                    -32600,
                    "invalid request: MCP session already initialized",
                ));
            }
            if let Some(client_ver) = params.get("protocolVersion").and_then(Value::as_str) {
                if client_ver.is_empty()
                    || client_ver.len() > 32
                    || !client_ver
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
                {
                    return Some(json_rpc_error_value(
                        req_id.clone(),
                        -32602,
                        "invalid MCP protocolVersion format during initialize negotiation",
                    ));
                }
            }
            if let Some(name) = params
                .get("clientInfo")
                .and_then(|c| c.get("name"))
                .and_then(Value::as_str)
            {
                let sanitized: String = name
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                    .take(48)
                    .collect();
                if !sanitized.is_empty() {
                    ctrl.client_name = sanitized;
                }
            }
            ctrl.lifecycle = SessionLifecycleState::Initializing;
            let val = json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "serverInfo": {
                    "name": "prompt2aws-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false },
                    "prompts": { "listChanged": false },
                    "logging": {},
                    "experimental": {
                        "edge_description": true,
                        "max_edge_description_bytes": p2a_schema::MAX_EDGE_DESCRIPTION_BYTES
                    }
                }
            });
            Some(match format_rpc_reply_value(req_id, val) {
                Ok(v) => v,
                Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
            })
        }
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": { "status": "ok" }
        })),
        "shutdown" => {
            ctrl.lifecycle = SessionLifecycleState::Closing;
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": { "status": "shutdown" }
            }))
        }
        _ if ctrl.lifecycle != SessionLifecycleState::Ready => Some(json_rpc_error_value(
            req_id.clone(),
            -32600,
            "invalid request: session not initialized (send initialize + notifications/initialized)",
        )),
        "logging/setLevel" => match apply_logging_set_level(&mut ctrl, params) {
            Ok(val) => Some(json!({ "jsonrpc": "2.0", "id": req_id, "result": val })),
            Err((code, msg)) => Some(json_rpc_error_value(req_id.clone(), code, &msg)),
        },
        _ => None,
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
                    let handle = match self.resolve_runtime_handle() {
                        Ok(h) => h,
                        Err(err) => {
                            finish_active_request(&self.shared, &work.req_key);
                            return Some(wrap_tool_reply(&work.req_id, Err(err)));
                        }
                    };
                    Some(handle.block_on(execute_work_async(&work, &NoopProgressSink)))
                } else {
                    Some(execute_work_sync(&work))
                }
            }
        }
    }
}
