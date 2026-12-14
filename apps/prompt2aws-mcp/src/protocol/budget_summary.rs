//! Concise `<= 1 KiB` human summary builder for modern/2025-06-18 `content[0].text` (`M-P1-1`).

use p2a_security_core::Redactor;
use serde_json::{Map, Value};

use crate::protocol::budget::sanitize_mcp_value;
use crate::protocol::rpc_framing::ErrorRecovery;

pub const MAX_CONCISE_TEXT_SUMMARY_BYTES: usize = 1024;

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
