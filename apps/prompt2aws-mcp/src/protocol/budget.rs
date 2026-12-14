//! DTO whitelist sanitizer, relative export path guard, cursor pagination, and final-frame byte budget (`MCP-0`).

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use p2a_security_core::Redactor;
use serde_json::{json, Value};

pub(crate) use crate::protocol::budget_sanitize::{
    normalize_relative_export_path, whitelist_audit_details, whitelist_document_summary,
    whitelist_provenance, whitelist_version_summary,
};
pub use crate::protocol::budget_sanitize::{sanitize_mcp_value, sanitize_model_url};
pub(crate) use crate::protocol::budget_summary::{
    redact_and_sanitize_recovery, summarize_tool_payload_for_text,
};
pub(crate) use crate::protocol::cursor::{
    decode_cursor, encode_cursor, hash_filter_parts, insert_next_cursor, paginate_slice,
};
use crate::protocol::era::ProtocolEra;
use crate::protocol::rpc_framing::ToolExecError;
use crate::tools::MCP_RESULT_VERSION;

/// Hard maximum serialized JSON-RPC 2.0 response frame size (`512 KiB`).
pub const MAX_RESPONSE_BYTES: usize = 512 * 1024;
/// Preview/query target serialized JSON-RPC 2.0 response frame size (`256 KiB`).
pub const TARGET_PREVIEW_BYTES: usize = 256 * 1024;
/// Default page size for list endpoints when `limit` is omitted.
pub const DEFAULT_LIST_PAGE_SIZE: usize = 50;
/// Hard ceiling on list pagination page size.
pub const MAX_LIST_PAGE_SIZE: usize = 200;

/// Measures the exact serialized JSON-RPC 2.0 frame size (`<= 1 KiB` summary text + `structuredContent`)
/// AFTER sanitization, `Redactor`, and JSON string escaping (`M-P1-1`: single payload, no duplication).
pub(crate) fn measure_tool_frame_bytes(structured: &Value) -> usize {
    let mut clean = structured.clone();
    sanitize_mcp_value(&mut clean);
    let summary_text = summarize_tool_payload_for_text(&clean);
    let frame = json!({
        "jsonrpc": "2.0",
        "id": 0,
        "result": {
            "isError": false,
            "x-p2a-result-version": MCP_RESULT_VERSION,
            "content": [{ "type": "text", "text": summary_text }],
            "structuredContent": clean
        }
    });
    serde_json::to_vec(&frame).map_or(usize::MAX, |v| v.len())
}

/// Constructs an `x-p2a-result-version: 2` tool result value after sanitization and redaction,
/// tailored to `ProtocolEra`:
/// - `Modern20260728` / `Initialize20250618`: concise `<= 1 KiB` summary in `content[0].text` + full `structuredContent`.
/// - `Legacy20250326`: full sanitized JSON in `content[0].text`, omitting `structuredContent` (no duplication).
pub(crate) fn finalize_tool_result_frame_for_era(
    req_id: &Value,
    era: ProtocolEra,
    is_error: bool,
    text: Option<String>,
    mut structured: Value,
) -> Result<Value, (i32, String)> {
    sanitize_mcp_value(&mut structured);

    let result_val = if matches!(
        era,
        ProtocolEra::Modern20260728 | ProtocolEra::Initialize20250618
    ) {
        let raw_summary = match text {
            Some(t) if t.len() <= 1024 => t,
            _ => summarize_tool_payload_for_text(&structured),
        };
        let (clean_text, _) = Redactor::new().redact_text(&raw_summary);
        let bounded_text = crate::protocol::budget_summary::truncate_utf8_bytes(&clean_text, 1024);
        json!({
            "isError": is_error,
            "x-p2a-result-version": MCP_RESULT_VERSION,
            "content": [{ "type": "text", "text": bounded_text }],
            "structuredContent": structured
        })
    } else {
        let full_text = match text {
            Some(t) => t,
            None => serde_json::to_string(&structured).unwrap_or_else(|_| structured.to_string()),
        };
        let (clean_text, _) = Redactor::new().redact_text(&full_text);
        json!({
            "isError": is_error,
            "x-p2a-result-version": MCP_RESULT_VERSION,
            "content": [{ "type": "text", "text": clean_text }]
        })
    };

    if serialized_rpc_result_bytes(req_id, &result_val) <= MAX_RESPONSE_BYTES {
        return Ok(result_val);
    }

    Err((
        -32000,
        format!(
            "MCP response exceeded bounded byte limit ({MAX_RESPONSE_BYTES} bytes); use pagination cursor or page_id"
        ),
    ))
}

/// Formats a `ToolExecError` into an `x-p2a-result-version: 2` `isError: true` result frame.
pub(crate) fn format_tool_error_result_for_era(
    req_id: &Value,
    era: ProtocolEra,
    err: ToolExecError,
) -> Value {
    let (clean_msg, _) = Redactor::new().redact_text(&err.message);
    let mut err_obj = serde_json::Map::new();
    err_obj.insert("code".to_string(), json!(err.code));
    err_obj.insert("message".to_string(), json!(clean_msg));
    err_obj.insert("retryable".to_string(), json!(err.retryable));
    err_obj.insert("legacy_rpc_code".to_string(), json!(err.legacy_rpc_code));
    if let Some(rec) = err.recovery {
        err_obj.insert("recovery".to_string(), redact_and_sanitize_recovery(*rec));
    }
    let structured = json!({
        "x-p2a-result-version": MCP_RESULT_VERSION,
        "error": Value::Object(err_obj)
    });
    let text_override = if matches!(era, ProtocolEra::Legacy20250326) {
        None
    } else {
        Some(summarize_tool_payload_for_text(&structured))
    };
    finalize_tool_result_frame_for_era(req_id, era, true, text_override, structured).unwrap_or_else(
        |_| {
            json!({
                "isError": true,
                "x-p2a-result-version": MCP_RESULT_VERSION,
                "content": [{ "type": "text", "text": "MCP tool error (message truncated)" }],
                "structuredContent": {
                    "x-p2a-result-version": MCP_RESULT_VERSION,
                    "error": {
                        "code": "RESPONSE_TOO_LARGE",
                        "message": "MCP tool error exceeded frame budget",
                        "retryable": false,
                        "legacy_rpc_code": -32000
                    }
                }
            })
        },
    )
}

/// Builds a multimodal image + summary tool result frame and checks the COMPLETE serialized
/// JSON-RPC 2.0 response frame against `MAX_RESPONSE_BYTES` (`512 KiB`).
/// Never duplicates image base64 inside `content[0].text` or `structuredContent`.
pub(crate) fn try_build_multimodal_tool_frame_for_era(
    req_id: &Value,
    era: ProtocolEra,
    mut summary_structured: Value,
    image_bytes: &[u8],
    mime_type: &str,
) -> Result<Value, usize> {
    sanitize_mcp_value(&mut summary_structured);
    let b64 = BASE64_STANDARD.encode(image_bytes);
    let result_val = if matches!(era, ProtocolEra::Legacy20250326) {
        let raw_summary = serde_json::to_string(&summary_structured)
            .unwrap_or_else(|_| summary_structured.to_string());
        let (clean_text, _) = Redactor::new().redact_text(&raw_summary);
        json!({
            "isError": false,
            "x-p2a-result-version": MCP_RESULT_VERSION,
            "content": [
                { "type": "text", "text": clean_text },
                { "type": "image", "data": b64, "mimeType": mime_type }
            ]
        })
    } else {
        let summary_text = summarize_tool_payload_for_text(&summary_structured);
        let (clean_text, _) = Redactor::new().redact_text(&summary_text);
        json!({
            "isError": false,
            "x-p2a-result-version": MCP_RESULT_VERSION,
            "content": [
                { "type": "text", "text": clean_text },
                { "type": "image", "data": b64, "mimeType": mime_type }
            ],
            "structuredContent": summary_structured
        })
    };
    let total_bytes = serialized_rpc_result_bytes(req_id, &result_val);
    if total_bytes <= MAX_RESPONSE_BYTES {
        Ok(result_val)
    } else {
        Err(total_bytes)
    }
}

#[cfg(test)]
pub(crate) fn try_build_multimodal_tool_frame(
    req_id: &Value,
    summary_structured: Value,
    image_bytes: &[u8],
    mime_type: &str,
) -> Result<Value, usize> {
    try_build_multimodal_tool_frame_for_era(
        req_id,
        ProtocolEra::Initialize20250618,
        summary_structured,
        image_bytes,
        mime_type,
    )
}

/// Builds an MCP binary `resources/read` result (`contents: [{ uri, mimeType, blob }]`) and checks
/// the COMPLETE serialized JSON-RPC 2.0 frame against `MAX_RESPONSE_BYTES` (`512 KiB`).
pub(crate) fn try_build_binary_resource_frame(
    req_id: &Value,
    uri: &str,
    mime_type: &str,
    image_bytes: &[u8],
) -> Result<Value, usize> {
    let (clean_uri, _) = Redactor::new().redact_text(uri);
    let b64 = BASE64_STANDARD.encode(image_bytes);
    let result_val = json!({
        "contents": [{
            "uri": clean_uri,
            "mimeType": mime_type,
            "blob": b64
        }]
    });
    let total_bytes = serialized_rpc_result_bytes(req_id, &result_val);
    if total_bytes <= MAX_RESPONSE_BYTES {
        Ok(result_val)
    } else {
        Err(total_bytes)
    }
}

/// Paginates `tools/list` directly into a complete serialized JSON-RPC 2.0 response line
/// (`MAX_RESPONSE_BYTES` checked) without cloning or re-serializing cached tool schema ASTs.
pub(crate) fn format_tools_list_reply_line(
    req_id: &Value,
    tools: &[std::borrow::Cow<'static, str>],
    offset: usize,
    limit: usize,
    filter_hash: &str,
    schema_version: u32,
) -> Result<String, (i32, String)> {
    let id_json = serde_json::to_string(req_id).unwrap_or_else(|_| "null".to_string());
    let total = tools.len();
    let start = offset.min(total);
    let mut take = limit.min(total.saturating_sub(start));
    if take == 0 {
        let out = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id_json},\"result\":{{\"tools\":[],\"x-p2a-schema-version\":{schema_version}}}}}"
        );
        return if out.len() <= MAX_RESPONSE_BYTES {
            Ok(out)
        } else {
            Err((
                -32000,
                format!("MCP response exceeded bounded byte limit ({MAX_RESPONSE_BYTES} bytes)"),
            ))
        };
    }

    loop {
        let end = start + take;
        let next_cursor = (end < total).then(|| encode_cursor("tools/list", filter_hash, end));
        let cursor_tail = match next_cursor.as_deref() {
            Some(c) => {
                let c_json = serde_json::to_string(c).unwrap_or_else(|_| "\"\"".to_string());
                format!(",\"nextCursor\":{c_json}")
            }
            None => String::new(),
        };
        let tools_bytes: usize = tools[start..end].iter().map(|s| s.len() + 1).sum();
        let est_total = 80 + id_json.len() + tools_bytes + cursor_tail.len();
        if est_total <= MAX_RESPONSE_BYTES {
            let mut out = String::with_capacity(est_total);
            out.push_str("{\"jsonrpc\":\"2.0\",\"id\":");
            out.push_str(&id_json);
            out.push_str(",\"result\":{\"tools\":[");
            for (idx, item) in tools[start..end].iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(item.as_ref());
            }
            out.push_str("],\"x-p2a-schema-version\":");
            out.push_str(&schema_version.to_string());
            out.push_str(&cursor_tail);
            out.push_str("}}");
            if out.len() <= MAX_RESPONSE_BYTES {
                return Ok(out);
            }
        }
        if take <= 1 {
            return Err((
                -32000,
                format!(
                    "MCP tool descriptor exceeds bounded byte limit ({MAX_RESPONSE_BYTES} bytes)"
                ),
            ));
        }
        take = if take > 4 { take / 2 } else { take - 1 };
    }
}

/// Paginates `tools/list` while verifying serialized JSON-RPC response size against `MAX_RESPONSE_BYTES`.
pub(crate) fn paginate_cached_tools_by_byte_budget(
    req_id: &Value,
    tools: &[(std::borrow::Cow<'static, Value>, usize)],
    offset: usize,
    limit: usize,
    filter_hash: &str,
    schema_version: u32,
) -> Result<Value, (i32, String)> {
    let total = tools.len();
    let start = offset.min(total);
    let mut take = limit.min(total.saturating_sub(start));
    if take == 0 {
        return Ok(json!({
            "tools": [],
            "x-p2a-schema-version": schema_version
        }));
    }

    loop {
        let end = start + take;
        let next_cursor = (end < total).then(|| encode_cursor("tools/list", filter_hash, end));
        let sum_bytes: usize = tools[start..end]
            .iter()
            .map(|(_, b)| b.saturating_add(1))
            .sum();
        let est_total = sum_bytes.saturating_add(512);
        if est_total <= MAX_RESPONSE_BYTES - 1024 {
            let tools_arr: Vec<Value> = tools[start..end]
                .iter()
                .map(|(v, _)| v.as_ref().clone())
                .collect();
            let mut obj = serde_json::Map::new();
            obj.insert("tools".to_string(), Value::Array(tools_arr));
            obj.insert("x-p2a-schema-version".to_string(), json!(schema_version));
            insert_next_cursor(&mut obj, next_cursor.as_deref());
            return Ok(Value::Object(obj));
        }

        let tools_arr: Vec<Value> = tools[start..end]
            .iter()
            .map(|(v, _)| v.as_ref().clone())
            .collect();
        let mut obj = serde_json::Map::new();
        obj.insert("tools".to_string(), Value::Array(tools_arr));
        obj.insert("x-p2a-schema-version".to_string(), json!(schema_version));
        insert_next_cursor(&mut obj, next_cursor.as_deref());
        let candidate = Value::Object(obj);
        if serialized_rpc_result_bytes(req_id, &candidate) <= MAX_RESPONSE_BYTES {
            return Ok(candidate);
        }
        if take <= 1 {
            let bad_name = tools[start]
                .0
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("tool");
            return Err((
                -32000,
                format!(
                    "MCP tool descriptor '{bad_name}' alone exceeds bounded byte limit ({MAX_RESPONSE_BYTES} bytes)"
                ),
            ));
        }
        take = if take > 4 { take / 2 } else { take - 1 };
    }
}

/// Enforces `Redactor` + `MAX_RESPONSE_BYTES` on non-tool JSON-RPC replies (`tools/list`, `resources/read`, etc.).
pub(crate) fn format_rpc_reply_value(
    req_id: &Value,
    mut val: Value,
) -> Result<Value, (i32, String)> {
    sanitize_mcp_value(&mut val);
    format_pre_sanitized_rpc_reply(req_id, val)
}

/// Wraps a pre-sanitized result (`tools/list`, binary `resources/read` blob) and checks `MAX_RESPONSE_BYTES`.
pub(crate) fn format_pre_sanitized_rpc_reply(
    req_id: &Value,
    val: Value,
) -> Result<Value, (i32, String)> {
    let bytes = serialized_rpc_result_bytes(req_id, &val);
    if bytes > MAX_RESPONSE_BYTES {
        return Err((
            -32000,
            format!("MCP response exceeded bounded byte limit ({MAX_RESPONSE_BYTES} bytes)"),
        ));
    }
    Ok(json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "result": val
    }))
}

struct CountingWriter(usize);

impl std::io::Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn serialized_rpc_result_bytes(req_id: &Value, result_val: &Value) -> usize {
    use std::io::Write as _;
    let mut cw = CountingWriter(0);
    if cw.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":").is_err()
        || serde_json::to_writer(&mut cw, req_id).is_err()
        || cw.write_all(b",\"result\":").is_err()
        || serde_json::to_writer(&mut cw, result_val).is_err()
        || cw.write_all(b"}").is_err()
    {
        return usize::MAX;
    }
    cw.0
}
