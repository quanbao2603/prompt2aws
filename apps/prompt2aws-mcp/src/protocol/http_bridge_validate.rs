//! Pure HTTP request/header/JSON-RPC validation and progress sink helpers for `McpHttpBridge` (`M3-3`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use p2a_ai::{AiProgressEvent, AiProgressSink};
use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use p2a_security_core::Redactor;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::protocol::budget::MAX_RESPONSE_BYTES;
use crate::protocol::era::{MCP_MODERN_PROTOCOL_VERSION, META_PROTOCOL_VERSION_KEY};
use crate::protocol::http_bridge::{McpHttpRejection, McpHttpRequest, McpHttpSseItem};
use crate::protocol::rpc_framing::is_valid_request_id;

/// Maximum incoming `POST /mcp` JSON body bytes (`ADR-020`: `<= 1 MiB`).
pub const MAX_MCP_HTTP_BODY_BYTES: usize = 1024 * 1024;
const SSE_PROGRESS_MIN_INTERVAL_MS: u64 = 200;

pub(crate) struct ValidatedHttpRpc {
    pub id: Option<Value>,
    pub method: String,
    pub params: Value,
    pub accepts_json: bool,
    pub accepts_sse: bool,
}

pub(crate) fn sanitize_http_client_label(raw: Option<&str>) -> String {
    let cleaned: String = raw
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(48)
        .collect();
    if cleaned.is_empty() {
        "http-mcp".to_string()
    } else {
        cleaned
    }
}

pub(crate) fn reject(status_code: u16, code: &str, message: impl Into<String>) -> McpHttpRejection {
    McpHttpRejection {
        status_code,
        code: code.to_string(),
        message: message.into(),
    }
}

pub(crate) fn validate_http_request(
    req: &McpHttpRequest,
) -> Result<ValidatedHttpRpc, McpHttpRejection> {
    if req.body.len() > MAX_MCP_HTTP_BODY_BYTES {
        return Err(reject(
            413,
            "BODY_TOO_LARGE",
            format!("HTTP /mcp request body exceeds {MAX_MCP_HTTP_BODY_BYTES} byte limit"),
        ));
    }
    validate_content_type(req.content_type.as_deref())?;
    let (accepts_json, accepts_sse) = parse_accept_header(req.accept.as_deref())?;

    let parsed: Value = serde_json::from_slice(&req.body)
        .map_err(|e| reject(400, "INVALID_JSON", format!("malformed JSON body: {e}")))?;
    let obj = parsed.as_object().ok_or_else(|| {
        reject(
            400,
            "BATCH_OR_NON_OBJECT_REJECTED",
            "HTTP /mcp accepts a single JSON-RPC 2.0 object only (batches rejected)",
        )
    })?;
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(reject(
            400,
            "INVALID_JSONRPC",
            "missing or invalid jsonrpc='2.0' field",
        ));
    }
    let method = obj
        .get("method")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .ok_or_else(|| reject(400, "INVALID_JSONRPC", "missing or empty JSON-RPC 'method'"))?
        .to_string();

    let params = match obj.get("params") {
        None => json!({}),
        Some(v) if v.is_object() || v.is_array() => v.clone(),
        Some(_) => {
            return Err(reject(
                400,
                "INVALID_JSONRPC",
                "invalid JSON-RPC 'params': expected object or array",
            ))
        }
    };

    let id = match obj.get("id") {
        None => None,
        Some(raw_id) if is_valid_request_id(raw_id) => Some(raw_id.clone()),
        Some(_) => {
            return Err(reject(
                400,
                "INVALID_REQUEST_ID",
                "invalid JSON-RPC request 'id': expected string or integer",
            ))
        }
    };

    validate_mcp_headers(req, &method, &params)?;

    Ok(ValidatedHttpRpc {
        id,
        method,
        params,
        accepts_json,
        accepts_sse,
    })
}

fn validate_content_type(ct: Option<&str>) -> Result<(), McpHttpRejection> {
    let media = ct
        .unwrap_or("")
        .split(';')
        .next()
        .map(str::trim)
        .unwrap_or("");
    if !media.eq_ignore_ascii_case("application/json") {
        return Err(reject(
            415,
            "UNSUPPORTED_MEDIA_TYPE",
            "Content-Type must be application/json",
        ));
    }
    Ok(())
}

fn parse_accept_header(accept: Option<&str>) -> Result<(bool, bool), McpHttpRejection> {
    let Some(raw) = accept.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok((true, false));
    };
    let mut accepts_json = false;
    let mut accepts_sse = false;
    for part in raw.split(',') {
        let media = part
            .split(';')
            .next()
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase();
        if media == "*/*" {
            accepts_json = true;
            accepts_sse = true;
        } else if media == "application/json" || media == "application/*" {
            accepts_json = true;
        } else if media == "text/event-stream" || media == "text/*" {
            accepts_sse = true;
        }
    }
    if !accepts_json && !accepts_sse {
        return Err(reject(
            406,
            "NOT_ACCEPTABLE",
            "Accept header must allow application/json or text/event-stream",
        ));
    }
    Ok((accepts_json, accepts_sse))
}

fn validate_mcp_headers(
    req: &McpHttpRequest,
    method: &str,
    params: &Value,
) -> Result<(), McpHttpRejection> {
    if let Some(raw_ver) = req.mcp_protocol_version.as_deref().map(str::trim) {
        if raw_ver != MCP_MODERN_PROTOCOL_VERSION {
            return Err(reject(
                400,
                "PROTOCOL_HEADER_MISMATCH",
                format!(
                    "MCP-Protocol-Version header '{raw_ver}' must match '{MCP_MODERN_PROTOCOL_VERSION}'"
                ),
            ));
        }
        if let Some(body_ver) = params
            .get("_meta")
            .and_then(|m| m.get(META_PROTOCOL_VERSION_KEY))
            .and_then(Value::as_str)
        {
            if body_ver != raw_ver {
                return Err(reject(
                    400,
                    "PROTOCOL_HEADER_MISMATCH",
                    "MCP-Protocol-Version header conflicts with body _meta protocol version",
                ));
            }
        }
    }
    if let Some(hdr_method) = req.mcp_method.as_deref().map(str::trim) {
        if hdr_method != method {
            return Err(reject(
                400,
                "METHOD_HEADER_MISMATCH",
                format!(
                    "Mcp-Method header '{hdr_method}' conflicts with JSON-RPC method '{method}'"
                ),
            ));
        }
    }
    if let Some(hdr_name) = req.mcp_name.as_deref().map(str::trim) {
        let body_name = params.get("name").and_then(Value::as_str);
        if hdr_name.is_empty()
            || !matches!(method, "tools/call" | "prompts/get")
            || body_name != Some(hdr_name)
        {
            return Err(reject(
                400,
                "NAME_HEADER_MISMATCH",
                "Mcp-Name header conflicts with JSON-RPC params.name or method",
            ));
        }
    }
    Ok(())
}

pub(crate) fn cap_http_json_reply(val: Value) -> Value {
    let serialized = val.to_string();
    if serialized.len() <= MAX_RESPONSE_BYTES {
        val
    } else {
        json!({
            "jsonrpc": "2.0",
            "id": val.get("id").cloned().unwrap_or(Value::Null),
            "error": {
                "code": -32000,
                "message": "MCP response exceeded bounded byte limit"
            }
        })
    }
}

pub(crate) struct HttpSseProgressSink {
    token: Value,
    seq: AtomicU64,
    started_at: Instant,
    last_emit_ms: AtomicU64,
    finished: Arc<AtomicBool>,
    cancel: Arc<AtomicCancelFlag>,
    tx: mpsc::Sender<McpHttpSseItem>,
}

impl HttpSseProgressSink {
    pub(crate) fn new(
        token: Value,
        finished: Arc<AtomicBool>,
        cancel: Arc<AtomicCancelFlag>,
        tx: mpsc::Sender<McpHttpSseItem>,
    ) -> Self {
        Self {
            token,
            seq: AtomicU64::new(0),
            started_at: Instant::now(),
            last_emit_ms: AtomicU64::new(u64::MAX),
            finished,
            cancel,
            tx,
        }
    }
}

impl AiProgressSink for HttpSseProgressSink {
    fn on_progress(&self, event: AiProgressEvent) {
        if self.finished.load(Ordering::Acquire) || self.cancel.is_cancelled() {
            return;
        }
        let elapsed_ms = self.started_at.elapsed().as_millis() as u64;
        let prev = self.last_emit_ms.load(Ordering::Acquire);
        if prev != u64::MAX && elapsed_ms.saturating_sub(prev) < SSE_PROGRESS_MIN_INTERVAL_MS {
            return;
        }
        if self
            .last_emit_ms
            .compare_exchange(prev, elapsed_ms, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let progress = self.seq.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        let (safe_msg, _) = Redactor::new().redact_text(&event.message);
        let data = json!({
            "jsonrpc": "2.0",
            "method": "notifications/progress",
            "params": {
                "progressToken": self.token,
                "progress": progress,
                "message": safe_msg
            }
        })
        .to_string();
        if data.len() <= MAX_RESPONSE_BYTES {
            let _ = self.tx.try_send(McpHttpSseItem {
                event: "message",
                data,
            });
        }
    }
}
