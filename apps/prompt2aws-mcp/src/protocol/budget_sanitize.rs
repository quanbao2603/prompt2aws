//! Recursive MCP DTO sanitizer, URL scrubber, whitelist projections, and path guard (`MCP-0`).

use p2a_ports::{DocumentSummary, DocumentVersionSummary};
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use crate::protocol::rpc_framing::ToolExecError;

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
