//! JSON-RPC 2.0 method dispatch, MCP lifecycle (`initialize`, `shutdown`), resource reads, and tool routing.

use std::sync::Arc;

use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use serde_json::{json, Value};

use crate::protocol::rpc_framing::{format_rpc_reply, json_rpc_error, parse_args};
use crate::protocol::{McpSession, MCP_PROTOCOL_VERSION, MCP_TOOL_SCHEMA_VERSION};
use crate::tools::{registered_tools, GetTopologyArgs, ValidateArchitectureArgs};

impl McpSession {
    /// Processes a single JSON-RPC 2.0 line. Returns `None` for notifications that expect no reply.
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

        let id = parsed.get("id").cloned();
        let method = parsed
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let params = parsed.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no `id` and expect no JSON-RPC response.
        if method == "notifications/cancelled" {
            if let Some(req_id_val) = params.get("requestId") {
                self.cancel_request(req_id_val);
            }
            return None;
        }
        if id.is_none() || method.starts_with("notifications/") {
            return None;
        }
        let req_id = id.unwrap_or(Value::Null);
        if self.shutdown_requested && method != "shutdown" {
            return Some(json_rpc_error(
                req_id,
                -32000,
                "MCP session has already shut down",
            ));
        }

        let req_key = req_id.to_string();
        let cancel_flag = Arc::new(AtomicCancelFlag::new());
        if self.cancelled_request_ids.remove(&req_key) {
            cancel_flag.cancel();
        }
        self.active_cancellations
            .insert(req_key.clone(), Arc::clone(&cancel_flag));

        let result = self.dispatch_method(method, &params, cancel_flag.as_ref());
        self.active_cancellations.remove(&req_key);
        Some(format_rpc_reply(req_id, result))
    }

    fn dispatch_method(
        &mut self,
        method: &str,
        params: &Value,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, (i32, String)> {
        match method {
            "initialize" => self.handle_initialize(params),
            "ping" => Ok(json!({ "status": "ok" })),
            "shutdown" => {
                self.shutdown_requested = true;
                Ok(json!({ "status": "shutdown" }))
            }
            "tools/list" => Ok(json!({
                "tools": registered_tools(),
                "x-p2a-schema-version": MCP_TOOL_SCHEMA_VERSION
            })),
            "tools/call" => self.handle_tool_call(params, cancel),
            "resources/list" => self.handle_resources_list(),
            "resources/read" => self.handle_resources_read(params),
            other => Err((-32601, format!("Method not found: '{other}'"))),
        }
    }

    fn handle_initialize(&mut self, params: &Value) -> Result<Value, (i32, String)> {
        if let Some(client_ver) = params.get("protocolVersion").and_then(Value::as_str) {
            // Negotiate protocol version: reject empty/oversized or non-ASCII protocol strings.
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

    fn handle_resources_list(&self) -> Result<Value, (i32, String)> {
        let docs = self
            .services
            .workspace()
            .list_documents()
            .map_err(|e| (-32000, e.to_string()))?;
        let mut resources = vec![json!({
            "uri": "p2a://catalog/summary",
            "name": "AWS Catalog Summary",
            "mimeType": "application/json"
        })];
        for d in docs {
            resources.push(json!({
                "uri": format!("p2a://documents/{}/topology", d.id),
                "name": format!("{} (topology)", d.title),
                "mimeType": "application/json"
            }));
            resources.push(json!({
                "uri": format!("p2a://documents/{}/validation", d.id),
                "name": format!("{} (validation)", d.title),
                "mimeType": "application/json"
            }));
        }
        Ok(json!({ "resources": resources }))
    }

    fn handle_resources_read(&self, params: &Value) -> Result<Value, (i32, String)> {
        let uri = params
            .get("uri")
            .and_then(Value::as_str)
            .ok_or_else(|| (-32602, "missing 'uri' parameter".to_string()))?;

        if uri == "p2a://catalog/summary" {
            let snap = self.services.catalog.snapshot();
            let c = snap.catalog();
            let text = json!({
                "asset_mode": snap.asset_mode().as_str(),
                "content_hash": c.content_hash,
                "counts": c.counts,
                "curated_services": snap.rules().services.len()
            })
            .to_string();
            return Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "application/json", "text": text }]
            }));
        }

        if let Some(rest) = uri.strip_prefix("p2a://documents/") {
            if let Some(doc_id) = rest.strip_suffix("/topology") {
                let payload = self.tool_get_topology(GetTopologyArgs {
                    document_id: doc_id.to_string(),
                    page_id: None,
                })?;
                return Ok(json!({
                    "contents": [{ "uri": uri, "mimeType": "application/json", "text": payload.to_string() }]
                }));
            }
            if let Some(doc_id) = rest.strip_suffix("/validation") {
                let payload = self.tool_validate_architecture(ValidateArchitectureArgs {
                    document_id: doc_id.to_string(),
                    strict_aws: false,
                })?;
                return Ok(json!({
                    "contents": [{ "uri": uri, "mimeType": "application/json", "text": payload.to_string() }]
                }));
            }
        }

        Err((-32004, format!("unknown resource URI '{uri}'")))
    }

    fn handle_tool_call(
        &mut self,
        params: &Value,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, (i32, String)> {
        if cancel.is_cancelled() {
            return Err((-32000, "MCP tool call cancelled by client".to_string()));
        }
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| (-32602, "missing tool 'name'".to_string()))?;
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        let payload = self.dispatch_tool(name, args, cancel)?;
        Ok(json!({
            "content": [{ "type": "text", "text": payload.to_string() }],
            "structuredContent": payload
        }))
    }

    fn dispatch_tool(
        &mut self,
        name: &str,
        args: Value,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, (i32, String)> {
        match name {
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
            unknown => Err((-32601, format!("unknown MCP tool '{unknown}'"))),
        }
    }
}
