//! Opt-in MCP Apps (`io.modelcontextprotocol/ui`) UI resources & strict CSP invariants (`M3-4`, `ADR-020`).
//!
//! Double-gated: advertised and served ONLY when BOTH `--enable-mcp-apps` is active on the server
//! AND the connecting host explicitly negotiates `io.modelcontextprotocol/ui`.

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::protocol::era::{ProtocolEra, META_CLIENT_CAPABILITIES_KEY};

/// Canonical MCP Apps extension capability key (`ADR-020` §2.1).
pub const MCP_APPS_EXTENSION_ID: &str = "io.modelcontextprotocol/ui";
/// Optional Google Antigravity aux-pane UI extension capability key (`P2-2`).
pub const ANTIGRAVITY_UI_EXTENSION_ID: &str = "com.google.antigravity/ui";
/// Canonical MCP Apps UI resource MIME type.
pub const MCP_APP_MIME_TYPE: &str = "text/html;profile=mcp-app";
/// Read-only diagram viewer UI resource URI (`ADR-020` §2.1).
pub const UI_URI_DIAGRAM_VIEWER: &str = "ui://prompt2aws/diagram-viewer";
/// Read-only proposal diff & handoff UI resource URI (`ADR-020` §2.1).
pub const UI_URI_PROPOSAL_DIFF: &str = "ui://prompt2aws/proposal-diff";
/// Strict per-asset byte budget (`< 16 KiB`).
pub const MAX_MCP_APP_HTML_BYTES: usize = 16 * 1024;

/// Embedded self-contained read-only diagram viewer HTML asset (`< 16 KiB`, zero CDN).
pub const DIAGRAM_VIEWER_HTML: &str = include_str!("../../assets/diagram_viewer.html");
/// Embedded self-contained read-only proposal diff & handoff HTML asset (`< 16 KiB`, zero CDN).
pub const PROPOSAL_DIFF_HTML: &str = include_str!("../../assets/proposal_diff.html");

/// Returns `true` iff the request negotiates `io.modelcontextprotocol/ui` for the given `ProtocolEra`.
/// - Legacy (`2025-03-26` / `2025-06-18`): `initialize.params.capabilities.extensions["io.modelcontextprotocol/ui"]`.
/// - Modern (`2026-07-28`): `params._meta["io.modelcontextprotocol/clientCapabilities"].extensions["io.modelcontextprotocol/ui"]`.
pub fn client_advertises_mcp_apps_for_era(era: ProtocolEra, params: &Value) -> bool {
    client_advertises_extension_for_era(era, params, MCP_APPS_EXTENSION_ID, true)
}

/// Returns `true` iff the host advertises optional `com.google.antigravity/ui` extension (`P2-2`).
pub fn client_advertises_antigravity_ui_for_era(era: ProtocolEra, params: &Value) -> bool {
    client_advertises_extension_for_era(era, params, ANTIGRAVITY_UI_EXTENSION_ID, false)
}

fn client_advertises_extension_for_era(
    era: ProtocolEra,
    params: &Value,
    ext_id: &str,
    check_mcp_mime: bool,
) -> bool {
    let caps = match era {
        ProtocolEra::Legacy20250326 | ProtocolEra::Initialize20250618 => {
            params.get("capabilities").and_then(Value::as_object)
        }
        ProtocolEra::Modern20260728 => params
            .get("_meta")
            .and_then(|m| m.get(META_CLIENT_CAPABILITIES_KEY))
            .and_then(Value::as_object),
    };
    let Some(caps) = caps else {
        return false;
    };
    let candidate = caps.get("extensions").and_then(|e| e.get(ext_id));
    if check_mcp_mime {
        capability_entry_supports_mcp_app(candidate)
    } else {
        candidate.is_some_and(|v| match v {
            Value::Bool(b) => *b,
            Value::Object(_) => true,
            _ => false,
        })
    }
}

/// Returns `true` iff modern per-request `_meta["io.modelcontextprotocol/clientCapabilities"]`
/// explicitly negotiates `io.modelcontextprotocol/ui` accepting `text/html;profile=mcp-app`.
pub fn client_advertises_mcp_apps(params: &Value) -> bool {
    client_advertises_mcp_apps_for_era(ProtocolEra::Modern20260728, params)
}

fn capability_entry_supports_mcp_app(entry: Option<&Value>) -> bool {
    let Some(val) = entry else {
        return false;
    };
    match val {
        Value::Bool(b) => *b,
        Value::Object(obj) => {
            let Some(mimes) = obj.get("mimeTypes").and_then(Value::as_array) else {
                return true;
            };
            if mimes.is_empty() {
                return true;
            }
            mimes.iter().any(|m| {
                m.as_str()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case(MCP_APP_MIME_TYPE))
            })
        }
        _ => false,
    }
}

/// Maps inspection/proposal tools to their read-only MCP App UI resource URI.
pub fn ui_resource_uri_for_tool(tool_name: &str) -> Option<&'static str> {
    match tool_name {
        "p2a_get_topology" | "p2a_render_preview_image" | "p2a_render_layout_summary" => {
            Some(UI_URI_DIAGRAM_VIEWER)
        }
        "p2a_get_proposal"
        | "p2a_propose_topology_patch"
        | "p2a_propose_ai_edit"
        | "p2a_propose_page_change"
        | "p2a_generate_architecture_preview"
        | "p2a_preview_finding_autofix"
        | "p2a_compare_workspace_drift"
        | "p2a_propose_diagram_to_iac"
        | "p2a_propose_iac_to_diagram"
        | "p2a_request_restore_version"
        | "p2a_request_delete_document"
        | "p2a_import_iac_preview"
        | "p2a_import_cloudformation_preview"
        | "p2a_import_drawio_preview"
        | "p2a_import_document_preview"
        | "p2a_discover_preview"
        | "p2a_compare_sources" => Some(UI_URI_PROPOSAL_DIFF),
        _ => None,
    }
}

/// Returns `_meta` (`ui` and optional `com.google.antigravity/ui` `aux_pane`) for UI-linked tools.
pub fn tool_ui_meta_for_host(
    tool_name: &str,
    include_mcp_apps: bool,
    include_antigravity_aux_pane: bool,
) -> Option<Value> {
    let uri = ui_resource_uri_for_tool(tool_name)?;
    let mut meta = serde_json::Map::new();
    if include_mcp_apps {
        meta.insert("ui".to_string(), json!({ "resourceUri": uri }));
    }
    if include_antigravity_aux_pane {
        meta.insert(
            ANTIGRAVITY_UI_EXTENSION_ID.to_string(),
            json!({
                "displayMode": "aux_pane",
                "resourceUri": uri
            }),
        );
    }
    (!meta.is_empty()).then_some(Value::Object(meta))
}

/// Returns the `_meta` object (`{ "ui": { "resourceUri": ... } }`) for UI-linked tools when active.
pub fn tool_ui_meta(tool_name: &str) -> Option<Value> {
    tool_ui_meta_for_host(tool_name, true, false)
}

/// Returns `true` when `uri` (without query parameters) names a built-in MCP App UI resource.
pub(crate) fn is_ui_resource_uri(base_uri: &str) -> bool {
    matches!(base_uri, UI_URI_DIAGRAM_VIEWER | UI_URI_PROPOSAL_DIFF)
}

/// Returns `resources/list` entries for MCP Apps UI resources (caller gates on `apps_active`).
pub fn ui_resource_descriptors() -> Vec<Value> {
    vec![
        json!({
            "uri": UI_URI_DIAGRAM_VIEWER,
            "name": "Interactive AWS Diagram Viewer",
            "description": "Read-only zoom, pan, page switcher, and element inspector (zero approve/commit controls).",
            "mimeType": MCP_APP_MIME_TYPE
        }),
        json!({
            "uri": UI_URI_PROPOSAL_DIFF,
            "name": "Proposal Inspection & Review Handoff",
            "description": "Read-only semantic diff, findings, cost delta, Web Canvas handoff URL, and copyable structured cli_argv (zero approve/commit controls).",
            "mimeType": MCP_APP_MIME_TYPE
        }),
    ]
}

/// Returns `resources/templates/list` entries for MCP Apps UI resources (caller gates on `apps_active`).
pub fn ui_resource_template_descriptors() -> Vec<Value> {
    vec![
        json!({
            "uriTemplate": UI_URI_DIAGRAM_VIEWER,
            "name": "Interactive AWS Diagram Viewer",
            "description": "Read-only zoom/pan/inspect diagram viewer UI resource (requires --enable-mcp-apps + io.modelcontextprotocol/ui).",
            "mimeType": MCP_APP_MIME_TYPE
        }),
        json!({
            "uriTemplate": UI_URI_PROPOSAL_DIFF,
            "name": "Proposal Inspection & Review Handoff",
            "description": "Read-only proposal diff & handoff UI resource (requires --enable-mcp-apps + io.modelcontextprotocol/ui).",
            "mimeType": MCP_APP_MIME_TYPE
        }),
    ]
}

/// Serves an embedded MCP App UI resource strictly when `apps_active` (`--enable-mcp-apps` AND
/// host `io.modelcontextprotocol/ui` negotiated).
pub(crate) fn read_ui_resource(uri: &str, apps_active: bool) -> Result<Value, (i32, String)> {
    let base_uri = uri.split_once('?').map_or(uri, |(b, _)| b);
    let html = match base_uri {
        UI_URI_DIAGRAM_VIEWER => DIAGRAM_VIEWER_HTML,
        UI_URI_PROPOSAL_DIFF => PROPOSAL_DIFF_HTML,
        _ => return Err((-32004, format!("unknown UI resource URI '{uri}'"))),
    };
    if !apps_active {
        return Err((
            -32601,
            format!(
                "UI resource '{base_uri}' is disabled (requires --enable-mcp-apps and host capability '{MCP_APPS_EXTENSION_ID}')"
            ),
        ));
    }
    if html.len() >= MAX_MCP_APP_HTML_BYTES {
        return Err((
            -32000,
            format!(
                "UI resource '{base_uri}' exceeds {} byte limit",
                MAX_MCP_APP_HTML_BYTES
            ),
        ));
    }
    Ok(json!({
        "contents": [{
            "uri": uri,
            "mimeType": MCP_APP_MIME_TYPE,
            "text": html,
            "_meta": {
                "ui": {
                    "csp": {
                        "connectDomains": [],
                        "resourceDomains": [],
                        "frameDomains": [],
                        "baseUriDomains": []
                    },
                    "prefersBorder": true
                }
            }
        }]
    }))
}

/// Verifies offline security, CSP integrity, size, and zero-self-approval invariants on MCP App HTML.
pub fn validate_mcp_app_html_invariants(html: &str) -> Result<(), String> {
    if html.len() >= MAX_MCP_APP_HTML_BYTES {
        return Err(format!(
            "HTML byte size {} must be < {MAX_MCP_APP_HTML_BYTES}",
            html.len()
        ));
    }
    let lower = html.to_ascii_lowercase();
    let forbidden = [
        "unsafe-inline",
        "unsafe-eval",
        "<foreignobject",
        "innerhtml",
        "outerhtml",
        "document.write",
        "insertadjacenthtml",
        "new function",
        "eval(",
        "https://",
        "fetch(",
        "xmlhttprequest",
        "websocket",
        "mcp_http_token",
        "session_token",
        "approval_token",
        "approve_and_commit",
        "proposals approve",
    ];
    for pat in forbidden {
        if lower.contains(pat) {
            return Err(format!("forbidden pattern '{pat}' found in MCP App HTML"));
        }
    }
    for hit in html.match_indices("http://") {
        let rest = &html[hit.0..];
        if !rest.starts_with("http://www.w3.org/2000/svg") {
            return Err("unexpected external http:// URL in MCP App HTML".to_string());
        }
    }
    let csp_prefix = "<meta http-equiv=\"Content-Security-Policy\" content=\"";
    let csp_start = html
        .find(csp_prefix)
        .ok_or_else(|| "missing Content-Security-Policy meta tag".to_string())?
        + csp_prefix.len();
    let csp_end = html[csp_start..]
        .find('"')
        .ok_or_else(|| "unterminated Content-Security-Policy meta tag".to_string())?
        + csp_start;
    let csp = &html[csp_start..csp_end];
    for req in [
        "default-src 'none'",
        "connect-src 'none'",
        "base-uri 'none'",
        "form-action 'none'",
        "object-src 'none'",
    ] {
        if !csp.contains(req) {
            return Err(format!("CSP missing required directive '{req}'"));
        }
    }
    if csp.to_ascii_lowercase().contains("frame-ancestors") {
        return Err(
            "CSP must not declare frame-ancestors (sandbox framing governed by ADR-020 §2.2)"
                .to_string(),
        );
    }
    if csp.contains('*') {
        return Err("CSP must not contain wildcard '*'".to_string());
    }

    let style_hash = extract_tag_sha256_b64(html, "<style>", "</style>")?;
    let script_hash = extract_tag_sha256_b64(html, "<script>", "</script>")?;
    if !csp.contains(&format!("'sha256-{style_hash}'")) {
        return Err("CSP style-src hash does not match <style> body".to_string());
    }
    if !csp.contains(&format!("'sha256-{script_hash}'")) {
        return Err("CSP script-src hash does not match <script> body".to_string());
    }
    Ok(())
}

/// Normalizes CRLF and bare CR newlines to LF per HTML5 §13.2.3.5 before CSP hashing.
fn normalize_html_newlines(input: &str) -> String {
    input.replace("\r\n", "\n").replace('\r', "\n")
}

fn extract_tag_sha256_b64(html: &str, open: &str, close: &str) -> Result<String, String> {
    let start = html
        .find(open)
        .ok_or_else(|| format!("missing {open} block"))?
        + open.len();
    let end = html[start..]
        .find(close)
        .ok_or_else(|| format!("missing {close} closing tag"))?
        + start;
    let normalized = normalize_html_newlines(&html[start..end]);
    let digest = Sha256::digest(normalized.as_bytes());
    Ok(BASE64_STANDARD.encode(digest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_mcp_app_assets_satisfy_all_security_invariants() {
        assert!(!DIAGRAM_VIEWER_HTML.contains('\r'));
        assert!(!PROPOSAL_DIFF_HTML.contains('\r'));
        assert_eq!(
            validate_mcp_app_html_invariants(DIAGRAM_VIEWER_HTML),
            Ok(())
        );
        assert_eq!(validate_mcp_app_html_invariants(PROPOSAL_DIFF_HTML), Ok(()));
    }

    #[test]
    fn validate_mcp_app_html_normalizes_crlf_and_rejects_tampered_blocks() {
        let diagram_crlf = DIAGRAM_VIEWER_HTML.replace('\n', "\r\n");
        let proposal_crlf = PROPOSAL_DIFF_HTML.replace('\n', "\r\n");
        assert_eq!(validate_mcp_app_html_invariants(&diagram_crlf), Ok(()));
        assert_eq!(validate_mcp_app_html_invariants(&proposal_crlf), Ok(()));

        let tampered_style = DIAGRAM_VIEWER_HTML.replacen("</style>", "/*tamper*/</style>", 1);
        let err_style = validate_mcp_app_html_invariants(&tampered_style);
        assert!(
            matches!(err_style, Err(ref msg) if msg.contains("hash does not match")),
            "unexpected style tamper result: {err_style:?}"
        );

        let tampered_script = DIAGRAM_VIEWER_HTML.replacen("</script>", "/*tamper*/</script>", 1);
        let err_script = validate_mcp_app_html_invariants(&tampered_script);
        assert!(
            matches!(err_script, Err(ref msg) if msg.contains("hash does not match")),
            "unexpected script tamper result: {err_script:?}"
        );
    }
}
