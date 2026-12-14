//! Pure HTTP request/header/JSON-RPC validation and progress sink helpers for `McpHttpBridge` (`M3-3`).

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use serde_json::{json, Value};

use crate::protocol::budget::MAX_RESPONSE_BYTES;
use crate::protocol::era::{MCP_MODERN_PROTOCOL_VERSION, META_PROTOCOL_VERSION_KEY};
use crate::protocol::http_bridge::{McpHttpRejection, McpHttpRequest};
use crate::protocol::rpc_framing::is_valid_request_id;

/// Maximum incoming `POST /mcp` JSON body bytes (`ADR-020`: `<= 1 MiB`).
pub const MAX_MCP_HTTP_BODY_BYTES: usize = 1024 * 1024;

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

pub(crate) fn validate_http_request_envelope(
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

pub(crate) fn parse_accept_header(accept: Option<&str>) -> Result<(bool, bool), McpHttpRejection> {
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

pub(crate) fn validate_mcp_headers(
    req: &McpHttpRequest,
    is_request: bool,
    method: &str,
    params: &Value,
) -> Result<(), McpHttpRejection> {
    if req.mcp_session_id.is_some() {
        return Err(reject(
            400,
            "HEADER_MISMATCH",
            "Mcp-Session-Id is invalid on stateless 2026-07-28 HTTP /mcp",
        ));
    }
    if is_request {
        let raw_ver = req
            .mcp_protocol_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                reject(
                    400,
                    "HEADER_MISMATCH",
                    format!(
                        "missing mandatory MCP-Protocol-Version header (expected '{MCP_MODERN_PROTOCOL_VERSION}')"
                    ),
                )
            })?;
        if raw_ver != MCP_MODERN_PROTOCOL_VERSION {
            return Err(reject(
                400,
                "HEADER_MISMATCH",
                format!(
                    "MCP-Protocol-Version header '{raw_ver}' must match '{MCP_MODERN_PROTOCOL_VERSION}'"
                ),
            ));
        }
        if let Some(body_ver_val) = params
            .get("_meta")
            .and_then(|m| m.get(META_PROTOCOL_VERSION_KEY))
        {
            if body_ver_val.as_str() != Some(raw_ver) {
                return Err(reject(
                    400,
                    "HEADER_MISMATCH",
                    "MCP-Protocol-Version header conflicts with body _meta protocol version",
                ));
            }
        }

        let hdr_method = req
            .mcp_method
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                reject(
                    400,
                    "HEADER_MISMATCH",
                    "missing mandatory Mcp-Method header",
                )
            })?;
        if hdr_method != method {
            return Err(reject(
                400,
                "HEADER_MISMATCH",
                format!(
                    "Mcp-Method header '{hdr_method}' conflicts with JSON-RPC method '{method}'"
                ),
            ));
        }

        match method {
            "tools/call" | "prompts/get" => {
                let raw_name = req.mcp_name.as_deref().ok_or_else(|| {
                    reject(
                        400,
                        "HEADER_MISMATCH",
                        format!("missing mandatory Mcp-Name header for '{method}'"),
                    )
                })?;
                let decoded_name = decode_mcp_name_header(raw_name)?;
                let body_name = params.get("name").and_then(Value::as_str);
                if body_name != Some(decoded_name.as_str()) {
                    return Err(reject(
                        400,
                        "HEADER_MISMATCH",
                        "Mcp-Name header conflicts with JSON-RPC params.name",
                    ));
                }
            }
            "resources/read" => {
                let raw_name = req.mcp_name.as_deref().ok_or_else(|| {
                    reject(
                        400,
                        "HEADER_MISMATCH",
                        "missing mandatory Mcp-Name header for 'resources/read'",
                    )
                })?;
                let decoded_uri = decode_mcp_name_header(raw_name)?;
                let body_uri = params.get("uri").and_then(Value::as_str);
                if body_uri != Some(decoded_uri.as_str()) {
                    return Err(reject(
                        400,
                        "HEADER_MISMATCH",
                        "Mcp-Name header conflicts with JSON-RPC params.uri",
                    ));
                }
            }
            _ => {
                if req.mcp_name.is_some() {
                    return Err(reject(
                        400,
                        "HEADER_MISMATCH",
                        format!("Mcp-Name header is not permitted for method '{method}'"),
                    ));
                }
            }
        }
    } else {
        if let Some(raw_ver) = req.mcp_protocol_version.as_deref().map(str::trim) {
            if raw_ver != MCP_MODERN_PROTOCOL_VERSION {
                return Err(reject(
                    400,
                    "HEADER_MISMATCH",
                    format!(
                        "MCP-Protocol-Version header '{raw_ver}' must match '{MCP_MODERN_PROTOCOL_VERSION}'"
                    ),
                ));
            }
        }
        if let Some(hdr_method) = req.mcp_method.as_deref().map(str::trim) {
            if hdr_method != method {
                return Err(reject(
                    400,
                    "HEADER_MISMATCH",
                    format!(
                        "Mcp-Method header '{hdr_method}' conflicts with JSON-RPC notification '{method}'"
                    ),
                ));
            }
        }
        if req.mcp_name.is_some() {
            return Err(reject(
                400,
                "HEADER_MISMATCH",
                "Mcp-Name header is not permitted on JSON-RPC notifications",
            ));
        }
    }
    Ok(())
}

fn decode_mcp_name_header(raw: &str) -> Result<String, McpHttpRejection> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(reject(
            400,
            "HEADER_MISMATCH",
            "Mcp-Name header must be non-empty and free of control characters",
        ));
    }
    if let Some(rest) = trimmed.strip_prefix("=?base64?") {
        let Some(b64) = rest.strip_suffix("?=") else {
            return Err(reject(
                400,
                "HEADER_MISMATCH",
                "malformed Mcp-Name Base64 sentinel",
            ));
        };
        let bytes = BASE64_STANDARD.decode(b64).map_err(|_| {
            reject(
                400,
                "HEADER_MISMATCH",
                "malformed Mcp-Name Base64 sentinel payload",
            )
        })?;
        let decoded = String::from_utf8(bytes).map_err(|_| {
            reject(
                400,
                "HEADER_MISMATCH",
                "Mcp-Name Base64 sentinel did not decode to valid UTF-8",
            )
        })?;
        if decoded.is_empty() || decoded.chars().any(char::is_control) {
            return Err(reject(
                400,
                "HEADER_MISMATCH",
                "decoded Mcp-Name must be non-empty and free of control characters",
            ));
        }
        Ok(decoded)
    } else {
        Ok(trimmed.to_string())
    }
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
