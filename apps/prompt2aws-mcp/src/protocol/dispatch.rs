//! JSON-RPC 2.0 request/batch validation, MCP `2025-03-26` lifecycle state machine, and tool routing (`MCP-0`).

use std::sync::Arc;

use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use serde_json::{json, Value};

use crate::protocol::budget::{
    decode_cursor, finalize_tool_result_frame, format_rpc_reply_value, format_tool_error_result,
    hash_filter_parts, insert_next_cursor, paginate_slice, DEFAULT_LIST_PAGE_SIZE,
    MAX_LIST_PAGE_SIZE, MAX_RESPONSE_BYTES,
};
use crate::protocol::rpc_framing::{
    is_valid_request_id, json_rpc_error, json_rpc_error_value, parse_args, request_id_key,
    ToolExecError,
};
use crate::protocol::{McpSession, SessionLifecycleState, MCP_PROTOCOL_VERSION};
use crate::tools::{
    find_enabled_tool, registered_tools_for, toolsets_filter_key, ToolExecutionPolicy,
    MCP_TOOL_SCHEMA_VERSION,
};

/// Maximum JSON-RPC 2.0 request objects accepted in a single batch array.
pub const MAX_BATCH_ITEMS: usize = 16;

impl McpSession {
    /// Processes a single JSON-RPC 2.0 line (object or bounded batch array).
    /// Returns `None` for notifications or batches consisting solely of notifications.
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
            Value::Array(items) => self.handle_batch(items),
            Value::Object(_) => self.handle_single_object(parsed, false).map(|v| {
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

    fn handle_batch(&mut self, items: Vec<Value>) -> Option<String> {
        if items.is_empty() || items.len() > MAX_BATCH_ITEMS {
            return Some(json_rpc_error(
                Value::Null,
                -32600,
                &format!("invalid JSON-RPC batch: expected 1..={MAX_BATCH_ITEMS} items"),
            ));
        }

        let mut replies = Vec::new();
        for item in items {
            if let Some(reply) = self.handle_single_object(item, true) {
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

    fn handle_single_object(&mut self, parsed: Value, in_batch: bool) -> Option<Value> {
        let Some(obj) = parsed.as_object() else {
            return Some(json_rpc_error_value(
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
            return Some(json_rpc_error_value(
                reply_id,
                -32600,
                "invalid JSON-RPC version; expected '2.0'",
            ));
        }

        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            return Some(json_rpc_error_value(
                reply_id,
                -32600,
                "missing or invalid JSON-RPC 'method'",
            ));
        };
        if method.is_empty() {
            return Some(json_rpc_error_value(
                reply_id,
                -32600,
                "JSON-RPC 'method' must not be empty",
            ));
        }

        if in_batch && method == "initialize" {
            return Some(json_rpc_error_value(
                reply_id,
                -32600,
                "initialize is not allowed inside a JSON-RPC batch",
            ));
        }

        let params = match obj.get("params") {
            None => json!({}),
            Some(v) if v.is_object() || v.is_array() => v.clone(),
            Some(_) => {
                raw_id?;
                return Some(json_rpc_error_value(
                    reply_id,
                    -32602,
                    "invalid JSON-RPC 'params': expected object or array",
                ));
            }
        };

        // Notifications have no `id` field and expect no JSON-RPC response.
        let Some(id_val) = raw_id else {
            self.handle_notification(method, &params);
            return None;
        };

        if !is_valid_request_id(id_val) {
            return Some(json_rpc_error_value(
                Value::Null,
                -32600,
                "invalid JSON-RPC request 'id': expected string or integer",
            ));
        }
        let req_id = id_val.clone();

        if self.state == SessionLifecycleState::Closing {
            return Some(json_rpc_error_value(
                req_id,
                -32600,
                "MCP session has already shut down",
            ));
        }

        if method == "initialize" {
            if self.state != SessionLifecycleState::Uninitialized {
                return Some(json_rpc_error_value(
                    req_id,
                    -32600,
                    "invalid request: MCP session already initialized",
                ));
            }
        } else if method != "ping"
            && method != "shutdown"
            && self.state != SessionLifecycleState::Ready
        {
            return Some(json_rpc_error_value(
                req_id,
                -32600,
                "invalid request: session not initialized (send initialize + notifications/initialized)",
            ));
        }

        let req_key = request_id_key(&req_id);
        if self.active_cancellations.contains_key(&req_key) {
            return Some(json_rpc_error_value(
                req_id,
                -32600,
                "duplicate active JSON-RPC request id",
            ));
        }

        let cancel_flag = Arc::new(AtomicCancelFlag::new());
        if self.remove_pre_cancelled(&req_key) {
            cancel_flag.cancel();
        }
        self.active_cancellations
            .insert(req_key.clone(), Arc::clone(&cancel_flag));

        let reply = self.dispatch_request(&req_id, method, &params, cancel_flag.as_ref());
        self.active_cancellations.remove(&req_key);
        Some(reply)
    }

    fn handle_notification(&mut self, method: &str, params: &Value) {
        if method == "notifications/cancelled" {
            if let Some(req_id_val) = params.get("requestId") {
                self.cancel_request(req_id_val);
            }
            return;
        }
        if method == "notifications/initialized"
            && self.state == SessionLifecycleState::Initializing
        {
            self.state = SessionLifecycleState::Ready;
        }
    }

    fn dispatch_request(
        &mut self,
        req_id: &Value,
        method: &str,
        params: &Value,
        cancel: &dyn CancellationCheck,
    ) -> Value {
        if method == "tools/call" {
            return match self.handle_tool_call(req_id, params, cancel) {
                Ok(val) => json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": val
                }),
                Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
            };
        }

        let res = match method {
            "initialize" => self.handle_initialize(params),
            "ping" => Ok(json!({ "status": "ok" })),
            "shutdown" => {
                self.state = SessionLifecycleState::Closing;
                Ok(json!({ "status": "shutdown" }))
            }
            "tools/list" => self.handle_tools_list(params),
            "resources/list" => self.handle_resources_list(params),
            "resources/read" => self.handle_resources_read(params),
            other => Err((-32601, format!("Method not found: '{other}'"))),
        };
        match res.and_then(|v| format_rpc_reply_value(req_id, v)) {
            Ok(reply) => reply,
            Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
        }
    }

    fn handle_initialize(&mut self, params: &Value) -> Result<Value, (i32, String)> {
        if let Some(client_ver) = params.get("protocolVersion").and_then(Value::as_str) {
            if client_ver.is_empty()
                || client_ver.len() > 32
                || !client_ver
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
            {
                return Err((
                    -32602,
                    "invalid MCP protocolVersion format during initialize negotiation".to_string(),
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
                self.client_name = sanitized;
            }
        }
        self.state = SessionLifecycleState::Initializing;
        Ok(json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "serverInfo": {
                "name": "prompt2aws-mcp",
                "version": env!("CARGO_PKG_VERSION")
            },
            "capabilities": {
                "tools": { "listChanged": false },
                "resources": { "subscribe": false, "listChanged": false }
            }
        }))
    }

    fn handle_tools_list(&self, params: &Value) -> Result<Value, (i32, String)> {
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
        let toolset_key = toolsets_filter_key(&self.enabled_toolsets);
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

        let tools = registered_tools_for(&self.enabled_toolsets);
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

    fn handle_tool_call(
        &mut self,
        req_id: &Value,
        params: &Value,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, (i32, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| (-32602, "missing tool 'name'".to_string()))?;

        let Some(tool_entry) = find_enabled_tool(name, &self.enabled_toolsets) else {
            return Err((-32601, format!("unknown or disabled MCP tool '{name}'")));
        };

        if cancel.is_cancelled() {
            return Ok(format_tool_error_result(req_id, ToolExecError::cancelled()));
        }

        // Enforce --read-only explicitly via ToolExecutionPolicy BEFORE dispatch (never via readOnlyHint).
        if self.read_only && tool_entry.policy == ToolExecutionPolicy::MutatesWorkspaceOrDb {
            return Ok(format_tool_error_result(
                req_id,
                ToolExecError::read_only(name),
            ));
        }

        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        match self.dispatch_tool(name, args, cancel) {
            Ok(Ok(payload)) => {
                let text = serde_json::to_string(&payload).unwrap_or_else(|_| payload.to_string());
                finalize_tool_result_frame(req_id, false, text, payload)
            }
            Ok(Err(tool_err)) => Ok(format_tool_error_result(req_id, tool_err)),
            Err(proto_err) => Err(proto_err),
        }
    }

    fn dispatch_tool(
        &mut self,
        name: &str,
        args: Value,
        cancel: &dyn CancellationCheck,
    ) -> Result<Result<Value, ToolExecError>, (i32, String)> {
        let res = match name {
            "p2a_list_documents" => self.tool_list_documents(parse_args(args)?),
            "p2a_get_topology" => self.tool_get_topology(parse_args(args)?),
            "p2a_search_catalog" => Ok(self.tool_search_catalog(parse_args(args)?)),
            "p2a_validate_architecture" => self.tool_validate_architecture(parse_args(args)?),
            "p2a_propose_topology_patch" => self.tool_propose_topology_patch(parse_args(args)?),
            "p2a_generate_architecture_preview" => {
                self.tool_generate_architecture_preview(parse_args(args)?, cancel)
            }
            "p2a_commit_proposal" => self.tool_commit_proposal(parse_args(args)?),
            "p2a_export_architecture" => self.tool_export_architecture(parse_args(args)?, cancel),
            "p2a_list_versions" => self.tool_list_versions(parse_args(args)?),
            "p2a_request_restore_version" => self.tool_request_restore_version(parse_args(args)?),
            "p2a_create_document" => self.tool_create_document(parse_args(args)?),
            "p2a_generate_terraform" => self.tool_generate_terraform(parse_args(args)?),
            "p2a_estimate_pricing" => self.tool_estimate_pricing(parse_args(args)?),
            "p2a_run_simulation" => self.tool_run_simulation(parse_args(args)?, cancel),
            "p2a_discover_preview" => self.tool_discover_preview(parse_args(args)?, cancel),
            "p2a_render_layout_summary" => {
                self.tool_render_layout_summary(parse_args(args)?, cancel)
            }
            "p2a_review_architecture" => self.tool_review_architecture(parse_args(args)?),
            "p2a_evaluate_guardrails" => self.tool_evaluate_guardrails(parse_args(args)?),
            "p2a_validate_iac" => self.tool_validate_iac(parse_args(args)?),
            "p2a_import_iac_preview" => self.tool_import_iac_preview(parse_args(args)?),
            "p2a_import_cloudformation_preview" => self.tool_import_cfn_preview(parse_args(args)?),
            "p2a_compare_sources" => self.tool_compare_sources(parse_args(args)?),
            "p2a_propose_diagram_to_iac" => self.tool_propose_diagram_to_iac(parse_args(args)?),
            "p2a_propose_iac_to_diagram" => self.tool_propose_iac_to_diagram(parse_args(args)?),
            "p2a_get_drift_report" => self.tool_get_drift_report(parse_args(args)?),
            "p2a_preview_finding_autofix" => {
                self.tool_preview_finding_autofix(parse_args(args)?, cancel)
            }
            unknown => return Err((-32601, format!("unknown MCP tool '{unknown}'"))),
        };
        Ok(res)
    }
}
