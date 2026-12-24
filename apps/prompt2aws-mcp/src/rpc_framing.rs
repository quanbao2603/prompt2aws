//! Bounded stdio JSON-RPC 2.0 line framing, ID validation, error mapping, and CSPRNG helpers (`MCP-0`).

use std::io::{self, BufRead};
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_application::ApplicationError;
use p2a_ports::{PortError, PortErrorCategory};
use p2a_security_core::Redactor;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// Hard per-line framing cap on `stdin` JSON-RPC 2.0 requests (`4 MiB`).
pub const MAX_MCP_LINE_BYTES: usize = 4 * 1024 * 1024;

/// Bounded line-reading outcome for `stdio` JSON-RPC framing without unbounded allocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoundedLine {
    Eof,
    Line(String),
    TooLong,
}

/// Structured self-recovery metadata attached to common tool execution errors (`M-P1-2`).
#[derive(Debug, Clone, Serialize)]
pub struct ErrorRecovery {
    pub hint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Value>,
}

/// Typed tool execution error mapped into `x-p2a-result-version: 2` (`isError: true`).
#[derive(Debug, Clone)]
pub struct ToolExecError {
    pub code: String,
    pub message: String,
    pub retryable: bool,
    pub legacy_rpc_code: i32,
    pub recovery: Option<Box<ErrorRecovery>>,
}

impl ToolExecError {
    pub fn new(
        code: impl Into<String>,
        message: impl Into<String>,
        retryable: bool,
        legacy_rpc_code: i32,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            retryable,
            legacy_rpc_code,
            recovery: None,
        }
    }

    pub fn with_recovery(
        mut self,
        hint: impl Into<String>,
        suggested_tool: Option<&str>,
        context: Option<Value>,
    ) -> Self {
        self.recovery = Some(Box::new(ErrorRecovery {
            hint: hint.into(),
            suggested_tool: suggested_tool.map(str::to_string),
            context,
        }));
        self
    }

    pub fn from_app_err(err: ApplicationError) -> Self {
        let code = err.error_code().to_string();
        let retryable = err.is_retryable();
        let legacy_rpc_code = map_app_err_to_legacy_code(&err);
        let recovery = default_recovery_for_app_err(&err).map(Box::new);
        Self {
            code,
            message: err.to_string(),
            retryable,
            legacy_rpc_code,
            recovery,
        }
    }

    pub fn from_port_err(err: PortError) -> Self {
        Self::from_app_err(ApplicationError::Port(err))
    }

    pub fn not_found(code: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::new(code, msg, false, -32004)
    }

    pub fn conflict(code: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::new(code, msg, false, -32009)
    }

    pub fn policy_denied(code: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::new(code, msg, false, -32003)
    }

    pub fn invalid_input(code: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::new(code, msg, false, -32602)
    }

    pub fn internal(code: impl Into<String>, msg: impl Into<String>) -> Self {
        Self::new(code, msg, false, -32000)
    }

    pub fn cancelled() -> Self {
        Self::new(
            "CANCELLED",
            "MCP tool call cancelled by client",
            false,
            -32000,
        )
    }

    pub fn read_only(tool_name: &str) -> Self {
        Self::new(
            "READ_ONLY_MODE",
            format!("tool '{tool_name}' is blocked in --read-only mode"),
            false,
            -32003,
        )
    }

    pub fn into_rpc_pair(self) -> (i32, String) {
        (self.legacy_rpc_code, self.message)
    }
}

pub(crate) fn default_recovery_for_app_err(err: &ApplicationError) -> Option<ErrorRecovery> {
    match err {
        ApplicationError::EditGateConflict {
            actual_revision,
            actual_fingerprint,
            ..
        } => Some(ErrorRecovery {
            hint: format!(
                "Document changed concurrently (live_revision={actual_revision}). Re-read topology via p2a_get_topology and propose a rebased change."
            ),
            suggested_tool: Some("p2a_get_topology".to_string()),
            context: Some(json!({
                "live_revision": actual_revision,
                "live_topology_fingerprint": actual_fingerprint,
            })),
        }),
        ApplicationError::InvalidInput {
            code: "INVALID_POLICY_BUDGET",
            ..
        } => Some(ErrorRecovery {
            hint: "Supply a finite non-negative USD/month number (0.0 or greater) for monthly_budget_usd.".to_string(),
            suggested_tool: None,
            context: None,
        }),
        _ => None,
    }
}

pub(crate) fn map_app_err_to_legacy_code(err: &ApplicationError) -> i32 {
    match err {
        ApplicationError::NotFound { .. } | ApplicationError::PageNotFound { .. } => -32004,
        ApplicationError::EditGateConflict { .. } | ApplicationError::Conflict { .. } => -32009,
        ApplicationError::ApprovalRejected { .. } | ApplicationError::ValidationBlocked { .. } => {
            -32003
        }
        ApplicationError::Security(se) => match se.code() {
            "POLICY_DENIED"
            | "SECURITY_SSRF_BLOCKED"
            | "SECURITY_ORIGIN_REJECTED"
            | "SECURITY_AUTH_TOKEN_INVALID"
            | "SECURITY_APPROVAL_TOKEN_INVALID"
            | "SECURITY_APPROVAL_TOKEN_REPLAY" => -32003,
            "INVALID_URL" | "SECURITY_INVALID_URL" => -32602,
            _ => -32000,
        },
        ApplicationError::InvalidInput { .. } => -32602,
        ApplicationError::Port(pe) => match pe.category {
            PortErrorCategory::NotFound => -32004,
            PortErrorCategory::Conflict => -32009,
            PortErrorCategory::PolicyDenied => -32003,
            PortErrorCategory::NotSupported
            | PortErrorCategory::NotConfigured
            | PortErrorCategory::InvalidInput => -32602,
            _ => -32000,
        },
        _ => -32000,
    }
}

/// Reads one newline-delimited UTF-8 line from `reader` using strictly `O(max_bytes)` RAM.
pub fn read_bounded_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> io::Result<BoundedLine> {
    let mut buf: Vec<u8> = Vec::new();
    let mut exceeded = false;
    let mut saw_any = false;

    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if !saw_any {
                return Ok(BoundedLine::Eof);
            }
            if exceeded {
                return Ok(BoundedLine::TooLong);
            }
            if buf.ends_with(b"\r") {
                buf.pop();
            }
            let text = String::from_utf8(buf)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            return Ok(BoundedLine::Line(text));
        }
        saw_any = true;

        if let Some(nl_pos) = available.iter().position(|&b| b == b'\n') {
            let chunk = &available[..nl_pos];
            if !exceeded && buf.len().saturating_add(chunk.len()) <= max_bytes {
                buf.extend_from_slice(chunk);
            } else {
                exceeded = true;
                buf.clear();
            }
            reader.consume(nl_pos + 1);
            if exceeded {
                return Ok(BoundedLine::TooLong);
            }
            if buf.ends_with(b"\r") {
                buf.pop();
            }
            let text = String::from_utf8(buf)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            return Ok(BoundedLine::Line(text));
        }

        let avail_len = available.len();
        if !exceeded && buf.len().saturating_add(avail_len) <= max_bytes {
            buf.extend_from_slice(available);
        } else {
            exceeded = true;
            buf.clear();
        }
        reader.consume(avail_len);
    }
}

/// Formats a bounded JSON-RPC 2.0 line-too-long error for `stdout`.
pub fn json_rpc_line_too_long_error(max_bytes: usize) -> String {
    json_rpc_error(
        Value::Null,
        -32000,
        &format!("MCP request line exceeded maximum byte limit ({max_bytes} bytes)"),
    )
}

pub(crate) fn json_rpc_error_value(id: Value, code: i32, message: &str) -> Value {
    let (safe_msg, _) = Redactor::new().redact_text(message);
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": safe_msg
        }
    })
}

pub(crate) fn json_rpc_error_with_data(id: Value, code: i32, message: &str, data: Value) -> Value {
    let (safe_msg, _) = Redactor::new().redact_text(message);
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": safe_msg,
            "data": data
        }
    })
}

pub(crate) fn json_rpc_error(id: Value, code: i32, message: &str) -> String {
    json_rpc_error_value(id, code, message).to_string()
}

/// Validates MCP 2025-03-26 JSON-RPC request ID (`string` or `integer`, never `null`/float/object).
pub(crate) fn is_valid_request_id(id: &Value) -> bool {
    match id {
        Value::String(_) => true,
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

/// Preserves exact JSON type distinction (`1` -> `"n:1"` vs `"1"` -> `"s:\"1\""`).
pub(crate) fn request_id_key(id: &Value) -> String {
    match id {
        Value::Number(n) => format!("n:{n}"),
        Value::String(s) => format!("s:{s:?}"),
        other => other.to_string(),
    }
}

pub(crate) enum ToolReplyPayload {
    Json(Value),
    PrebuiltMultimodal(Value),
}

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

pub(crate) fn parse_tool_args<T: serde::de::DeserializeOwned>(
    tool_name: &str,
    args: Value,
) -> Result<T, ToolExecError> {
    parse_args(args).map_err(|(_code, msg)| invalid_tool_args_error(tool_name, &msg))
}

pub(crate) fn parse_args<T: serde::de::DeserializeOwned>(val: Value) -> Result<T, (i32, String)> {
    serde_json::from_value(val).map_err(|e| (-32602, format!("invalid tool arguments: {e}")))
}

pub(crate) fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn make_hash(prefix: &str, parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(b"|");
    }
    let digest = hex::encode(h.finalize());
    let short: String = digest.chars().take(16).collect();
    format!("{prefix}_{short}")
}
