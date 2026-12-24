//! Opaque filter-bound pagination cursors, DTO sanitizer, URL scrubber, and concise text summary builder (`MCP-0`, `M-P1-1`).

use p2a_ports::{DocumentSummary, DocumentVersionSummary};
use p2a_security_core::Redactor;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::rpc_framing::ErrorRecovery;

const CURSOR_PREFIX: &str = "p2a_cur_v1:";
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
pub const MAX_CONCISE_TEXT_SUMMARY_BYTES: usize = 1024;

#[derive(Debug, Serialize, Deserialize)]
struct CursorPayload {
    v: u8,
    scope: String,
    filter_hash: String,
    offset: usize,
}

/// Computes a deterministic 16-hex-char SHA-256 hash binding a pagination cursor to active filters/toolsets.
pub(crate) fn hash_filter_parts(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(b"|");
    }
    hex::encode(h.finalize()).chars().take(16).collect()
}

/// Encodes an opaque, filter-bound pagination cursor.
pub(crate) fn encode_cursor(scope: &str, filter_hash: &str, offset: usize) -> String {
    let payload = CursorPayload {
        v: 1,
        scope: scope.to_string(),
        filter_hash: filter_hash.to_string(),
        offset,
    };
    let raw = serde_json::to_vec(&payload).unwrap_or_default();
    format!("{CURSOR_PREFIX}{}", hex::encode(raw))
}

/// Validates and decodes an opaque pagination cursor, rejecting mismatched scope/filters with `-32602`.
pub(crate) fn decode_cursor(
    cursor: &str,
    expected_scope: &str,
    expected_filter_hash: &str,
) -> Result<usize, (i32, String)> {
    let hex_body = cursor
        .trim()
        .strip_prefix(CURSOR_PREFIX)
        .ok_or_else(|| (-32602, "invalid pagination cursor format".to_string()))?;
    let bytes = hex::decode(hex_body)
        .map_err(|_| (-32602, "invalid pagination cursor encoding".to_string()))?;
    let parsed: CursorPayload = serde_json::from_slice(&bytes)
        .map_err(|_| (-32602, "corrupt pagination cursor payload".to_string()))?;
    if parsed.v != 1 || parsed.scope != expected_scope || parsed.filter_hash != expected_filter_hash
    {
        return Err((
            -32602,
            "pagination cursor does not match current query scope or filters".to_string(),
        ));
    }
    Ok(parsed.offset)
}

/// Helper to insert `nextCursor` only when `Some` and return consistent pagination metadata.
pub(crate) fn paginate_slice<T: Clone>(
    items: &[T],
    offset: usize,
    limit: usize,
    scope: &str,
    filter_hash: &str,
) -> (Vec<T>, Option<String>) {
    let total = items.len();
    let start = offset.min(total);
    let end = start.saturating_add(limit).min(total);
    let page = items[start..end].to_vec();
    let next_cursor = if end < total {
        Some(encode_cursor(scope, filter_hash, end))
    } else {
        None
    };
    (page, next_cursor)
}

/// Inserts optional `nextCursor` into a JSON object map cleanly.
pub(crate) fn insert_next_cursor(map: &mut Map<String, Value>, next: Option<&str>) {
    if let Some(c) = next {
        map.insert("nextCursor".to_string(), Value::String(c.to_string()));
    }
}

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

pub(crate) fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let reserve = 3;
    let target = max_bytes.saturating_sub(reserve);
    let mut end = target.min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = s[..end].to_string();
    out.push_str("...");
    out
}

pub(crate) fn redact_and_sanitize_recovery(recovery: ErrorRecovery) -> Value {
    let redactor = Redactor::new();
    let (clean_hint, _) = redactor.redact_text(&recovery.hint);
    let mut obj = Map::new();
    obj.insert("hint".to_string(), Value::String(clean_hint));
    if let Some(tool) = recovery.suggested_tool {
        let (clean_tool, _) = redactor.redact_text(&tool);
        obj.insert("suggested_tool".to_string(), Value::String(clean_tool));
    }
    if let Some(mut ctx) = recovery.context {
        sanitize_mcp_value(&mut ctx);
        obj.insert("context".to_string(), ctx);
    }
    Value::Object(obj)
}

/// Builds a concise, human/LLM-readable summary string (`<= 1 KiB`) for `content[0].text`
/// when `structuredContent` already holds the complete machine JSON payload (`M-P1-1`).
pub(crate) fn summarize_tool_payload_for_text(structured: &Value) -> String {
    let Some(obj) = structured.as_object() else {
        return truncate_utf8_bytes(&structured.to_string(), MAX_CONCISE_TEXT_SUMMARY_BYTES);
    };

    if let Some(err) = obj.get("error").and_then(Value::as_object) {
        let code = err.get("code").and_then(Value::as_str).unwrap_or("ERROR");
        let msg = err.get("message").and_then(Value::as_str).unwrap_or("");
        let mut line = format!("[{code}] {msg}");
        if let Some(rec) = err.get("recovery").and_then(Value::as_object) {
            if let Some(hint) = rec.get("hint").and_then(Value::as_str) {
                line.push_str(" | Hint: ");
                line.push_str(hint);
            }
            if let Some(tool) = rec.get("suggested_tool").and_then(Value::as_str) {
                line.push_str(" (suggested_tool: ");
                line.push_str(tool);
                line.push(')');
            }
        }
        return truncate_utf8_bytes(&line, MAX_CONCISE_TEXT_SUMMARY_BYTES);
    }

    let mut parts: Vec<String> = Vec::new();
    for key in [
        "status",
        "kind",
        "document_id",
        "document_revision",
        "proposal_id",
        "page_id",
        "section",
        "estimate_status",
        "budget_evaluation",
        "effective_monthly_budget_usd",
        "guardrail_passed",
        "policy_guardrail_passed",
        "valid",
        "has_errors",
        "has_more",
        "nextCursor",
    ] {
        if let Some(v) = obj.get(key) {
            if !v.is_null() {
                let s = match v {
                    Value::String(st) => st.clone(),
                    other => other.to_string(),
                };
                parts.push(format!("{key}={s}"));
            }
        }
    }
    for (arr_key, label) in [
        ("documents", "documents"),
        ("versions", "versions"),
        ("proposals", "proposals"),
        ("pages", "pages"),
        ("items", "items"),
        ("findings", "findings"),
        ("issues", "issues"),
        ("results", "results"),
        ("events", "events"),
        ("files", "files"),
        ("profiles", "profiles"),
    ] {
        if let Some(arr) = obj.get(arr_key).and_then(Value::as_array) {
            parts.push(format!("{label}_count={}", arr.len()));
        }
    }
    if let Some(url) = obj
        .get("review_handoff")
        .and_then(|h| h.get("web_canvas_url"))
        .and_then(Value::as_str)
    {
        parts.push(format!("web_canvas_url={url}"));
    }

    let raw = if parts.is_empty() {
        serde_json::to_string(structured).unwrap_or_else(|_| "{}".to_string())
    } else {
        format!("OK: {} (see structuredContent)", parts.join(", "))
    };
    truncate_utf8_bytes(&raw, MAX_CONCISE_TEXT_SUMMARY_BYTES)
}
