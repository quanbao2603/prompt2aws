//! DTO whitelist sanitizer, relative export path guard, cursor pagination, and final-frame byte budget (`MCP-0`).

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use p2a_ports::{DocumentSummary, DocumentVersionSummary};
use p2a_security_core::Redactor;
use serde_json::{json, Value};

pub(crate) use crate::protocol::cursor::{
    decode_cursor, encode_cursor, hash_filter_parts, insert_next_cursor, paginate_slice,
};
use crate::protocol::rpc_framing::ToolExecError;
use crate::tools::{McpToolDescriptor, MCP_RESULT_VERSION};

/// Hard maximum serialized JSON-RPC 2.0 response frame size (`512 KiB`).
pub const MAX_RESPONSE_BYTES: usize = 512 * 1024;
/// Preview/query target serialized JSON-RPC 2.0 response frame size (`256 KiB`).
pub const TARGET_PREVIEW_BYTES: usize = 256 * 1024;
/// Default page size for list endpoints when `limit` is omitted.
pub const DEFAULT_LIST_PAGE_SIZE: usize = 50;
/// Hard ceiling on list pagination page size.
pub const MAX_LIST_PAGE_SIZE: usize = 200;

const FORBIDDEN_MCP_KEYS: &[&str] = &[
    "approval_binding",
    "approval_token",
    "token_id",
    "nonce",
    "token_nonce",
    "signature",
    "raw_prompt",
    "user_prompt",
    "layout_overrides",
    "layouts",
    "page_layouts",
    "page_layout",
    "snapshot_document",
];

const URL_KEY_NAMES: &[&str] = &["base_url", "url", "endpoint", "ministack_endpoint"];

/// Recursively strips secret/approval/geometry fields, sanitizes URLs, and applies `Redactor`.
pub fn sanitize_mcp_value(val: &mut Value) {
    sanitize_value_inner(val);
    let redactor = Redactor::new();
    redactor.redact_json_value(val);
}

fn sanitize_value_inner(val: &mut Value) {
    match val {
        Value::String(s) => {
            if s.contains("<mxCell") || s.contains("<mxfile") {
                *s = "[STRIPPED_RAW_DRAWIO_XML]".to_string();
            }
        }
        Value::Array(arr) => {
            for item in arr {
                sanitize_value_inner(item);
            }
        }
        Value::Object(map) => {
            let keys_to_remove: Vec<String> = map
                .keys()
                .filter(|k| {
                    let lower = k.trim().to_ascii_lowercase();
                    FORBIDDEN_MCP_KEYS.iter().any(|f| lower == *f)
                })
                .cloned()
                .collect();
            for k in keys_to_remove {
                map.remove(&k);
            }
            for (k, v) in map.iter_mut() {
                let lower = k.trim().to_ascii_lowercase();
                if URL_KEY_NAMES.iter().any(|u| lower == *u) {
                    if let Value::String(s) = v {
                        *s = sanitize_model_url(s);
                    }
                }
                sanitize_value_inner(v);
            }
        }
        _ => {}
    }
}

/// Strips userinfo (`user:pass@`), `?query`, and `#fragment` from HTTP/HTTPS URLs.
pub fn sanitize_model_url(raw: &str) -> String {
    let trimmed = raw.trim();
    let Some(scheme_end) = trimmed.find("://") else {
        return trimmed.to_string();
    };
    let scheme = &trimmed[..scheme_end + 3];
    let after_scheme = &trimmed[scheme_end + 3..];
    let without_frag = after_scheme.split('#').next().unwrap_or(after_scheme);
    let without_query = without_frag.split('?').next().unwrap_or(without_frag);
    let (authority, path) = match without_query.find('/') {
        Some(idx) => (&without_query[..idx], &without_query[idx..]),
        None => (without_query, ""),
    };
    let clean_authority = match authority.rsplit_once('@') {
        Some((_userinfo, host)) => host,
        None => authority,
    };
    format!("{scheme}{clean_authority}{path}")
}

/// Whitelists safe `DocumentSummary` fields for MCP commit/list payloads.
pub(crate) fn whitelist_document_summary(sum: &DocumentSummary) -> Value {
    let mut val = json!({
        "id": sum.id,
        "title": sum.title,
        "schema_version": sum.schema_version,
        "spec_revision": sum.spec_revision,
        "document_revision": sum.document_revision,
        "topology_fingerprint": sum.topology_fingerprint,
        "full_fingerprint": sum.full_fingerprint,
        "updated_at_epoch_secs": sum.updated_at_epoch_secs,
    });
    sanitize_mcp_value(&mut val);
    val
}

/// Whitelists safe `DocumentVersionSummary` fields for MCP commit/version payloads.
pub(crate) fn whitelist_version_summary(ver: &DocumentVersionSummary) -> Value {
    let mut val = json!({
        "version_id": ver.version_id,
        "document_id": ver.document_id,
        "document_revision": ver.document_revision,
        "parent_version_id": ver.parent_version_id,
        "actor": ver.actor,
        "summary": ver.summary,
        "topology_fingerprint": ver.topology_fingerprint,
        "full_fingerprint": ver.full_fingerprint,
        "created_at_epoch_secs": ver.created_at_epoch_secs,
    });
    sanitize_mcp_value(&mut val);
    val
}

/// Whitelists audit details / provenance values before persisting or returning via MCP.
pub(crate) fn whitelist_audit_details(mut val: Value) -> Value {
    sanitize_mcp_value(&mut val);
    val
}

/// Whitelists export/simulation/discovery provenance values before returning via MCP.
pub(crate) fn whitelist_provenance(mut val: Value) -> Value {
    sanitize_mcp_value(&mut val);
    val
}

/// Normalizes and validates a workspace-relative export path without exposing OS root directories.
pub(crate) fn normalize_relative_export_path(raw: &str) -> Result<String, ToolExecError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control()) {
        return Err(ToolExecError::invalid_input(
            "INVALID_EXPORT_PATH",
            "export relative path must be non-empty and free of control characters",
        ));
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err(ToolExecError::policy_denied(
            "PATH_TRAVERSAL_BLOCKED",
            "export path must be workspace-relative (leading slash rejected)",
        ));
    }
    if trimmed.as_bytes().get(1) == Some(&b':') {
        return Err(ToolExecError::policy_denied(
            "PATH_TRAVERSAL_BLOCKED",
            "export path must be workspace-relative (drive prefix rejected)",
        ));
    }
    let mut segments = Vec::new();
    for seg in trimmed.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(ToolExecError::policy_denied(
                "PATH_TRAVERSAL_BLOCKED",
                "export path must not contain '..' traversal segments",
            ));
        }
        segments.push(seg);
    }
    if segments.is_empty() {
        return Err(ToolExecError::invalid_input(
            "INVALID_EXPORT_PATH",
            "export path must name a file inside the workspace",
        ));
    }
    Ok(segments.join("/"))
}

/// Measures the exact serialized JSON-RPC 2.0 frame size (envelope + `content` + `structuredContent`)
/// AFTER sanitization, `Redactor`, and JSON string escaping.
pub(crate) fn measure_tool_frame_bytes(structured: &Value) -> usize {
    let mut clean = structured.clone();
    sanitize_mcp_value(&mut clean);
    let text = serde_json::to_string(&clean).unwrap_or_default();
    let frame = json!({
        "jsonrpc": "2.0",
        "id": 0,
        "result": {
            "isError": false,
            "x-p2a-result-version": MCP_RESULT_VERSION,
            "content": [{ "type": "text", "text": text }],
            "structuredContent": clean
        }
    });
    serde_json::to_vec(&frame).map_or(usize::MAX, |v| v.len())
}

/// Constructs an `x-p2a-result-version: 2` tool result value after sanitization and redaction,
/// enforcing `MAX_RESPONSE_BYTES` (512 KiB) on the complete serialized JSON-RPC 2.0 frame.
pub(crate) fn finalize_tool_result_frame(
    req_id: &Value,
    is_error: bool,
    text: String,
    mut structured: Value,
) -> Result<Value, (i32, String)> {
    sanitize_mcp_value(&mut structured);
    let (clean_text, _) = Redactor::new().redact_text(&text);

    let result_val = json!({
        "isError": is_error,
        "x-p2a-result-version": MCP_RESULT_VERSION,
        "content": [{ "type": "text", "text": clean_text }],
        "structuredContent": structured
    });

    let full_len = serialized_rpc_result_bytes(req_id, &result_val);
    if full_len <= MAX_RESPONSE_BYTES {
        return Ok(result_val);
    }

    // If duplicating payload in `content[0].text` pushed frame > 512 KiB while `structuredContent`
    // itself fits, replace text with a compact pointer so clients still get full `structuredContent`.
    if !is_error {
        let mut compacted = result_val.clone();
        if let Some(obj) = compacted.as_object_mut() {
            let compact_text = json!({
                "x-p2a-result-version": MCP_RESULT_VERSION,
                "text_truncated_for_frame_budget": true,
                "note": "Full sanitized payload is in structuredContent"
            })
            .to_string();
            obj.insert(
                "content".to_string(),
                json!([{ "type": "text", "text": compact_text }]),
            );
        }
        if serialized_rpc_result_bytes(req_id, &compacted) <= MAX_RESPONSE_BYTES {
            return Ok(compacted);
        }
    }

    Err((
        -32000,
        format!(
            "MCP response exceeded bounded byte limit ({MAX_RESPONSE_BYTES} bytes); use pagination cursor or page_id"
        ),
    ))
}

/// Formats a `ToolExecError` into an `x-p2a-result-version: 2` `isError: true` result frame.
pub(crate) fn format_tool_error_result(req_id: &Value, err: ToolExecError) -> Value {
    let (clean_msg, _) = Redactor::new().redact_text(&err.message);
    let structured = json!({
        "x-p2a-result-version": MCP_RESULT_VERSION,
        "error": {
            "code": err.code,
            "message": clean_msg,
            "retryable": err.retryable,
            "legacy_rpc_code": err.legacy_rpc_code
        }
    });
    finalize_tool_result_frame(req_id, true, clean_msg.clone(), structured).unwrap_or_else(|_| {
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
    })
}

/// Builds a multimodal image + summary tool result frame and checks the COMPLETE serialized
/// JSON-RPC 2.0 response frame against `MAX_RESPONSE_BYTES` (`512 KiB`).
/// Never duplicates image base64 inside `content[0].text` or `structuredContent`.
pub(crate) fn try_build_multimodal_tool_frame(
    req_id: &Value,
    mut summary_structured: Value,
    image_bytes: &[u8],
    mime_type: &str,
) -> Result<Value, usize> {
    sanitize_mcp_value(&mut summary_structured);
    let raw_summary = serde_json::to_string(&summary_structured)
        .unwrap_or_else(|_| summary_structured.to_string());
    let (clean_text, _) = Redactor::new().redact_text(&raw_summary);
    let b64 = BASE64_STANDARD.encode(image_bytes);

    let result_val = json!({
        "isError": false,
        "x-p2a-result-version": MCP_RESULT_VERSION,
        "content": [
            { "type": "text", "text": clean_text },
            { "type": "image", "data": b64, "mimeType": mime_type }
        ],
        "structuredContent": summary_structured
    });
    let total_bytes = serialized_rpc_result_bytes(req_id, &result_val);
    if total_bytes <= MAX_RESPONSE_BYTES {
        Ok(result_val)
    } else {
        Err(total_bytes)
    }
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

/// Paginates `tools/list` while measuring the complete serialized JSON-RPC response frame against
/// `MAX_RESPONSE_BYTES` (`512 KiB`), dynamically shrinking page slice so cursors always advance.
pub(crate) fn paginate_tools_by_byte_budget(
    req_id: &Value,
    tools: &[McpToolDescriptor],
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
        let mut obj = serde_json::Map::new();
        obj.insert("tools".to_string(), json!(&tools[start..end]));
        obj.insert("x-p2a-schema-version".to_string(), json!(schema_version));
        insert_next_cursor(&mut obj, next_cursor.as_deref());
        let candidate = Value::Object(obj);
        if serialized_rpc_result_bytes(req_id, &candidate) <= MAX_RESPONSE_BYTES {
            return Ok(candidate);
        }
        if take <= 1 {
            return Err((
                -32000,
                format!(
                    "MCP tool descriptor '{}' alone exceeds bounded byte limit ({MAX_RESPONSE_BYTES} bytes)",
                    tools[start].name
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

pub(crate) fn serialized_rpc_result_bytes(req_id: &Value, result_val: &Value) -> usize {
    let envelope = json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "result": result_val
    });
    serde_json::to_vec(&envelope).map_or(usize::MAX, |v| v.len())
}
