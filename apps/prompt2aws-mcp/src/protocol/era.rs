//! Dual-era MCP protocol handling: modern `2026-07-28` (`server/discover` + stateless `_meta`)
//! and legacy `2025-03-26` (`initialize` + `notifications/initialized`) (`M2-3` / `M2-4`).

use serde_json::{json, Value};

use crate::protocol::budget::format_rpc_reply_value;
use crate::protocol::mcp_apps::{
    client_advertises_mcp_apps, MCP_APPS_EXTENSION_ID, MCP_APP_MIME_TYPE,
};
use crate::protocol::rpc_framing::{json_rpc_error_value, json_rpc_error_with_data};
use crate::protocol::{SessionControlState, SessionLifecycleState};

/// Legacy stateful MCP protocol revision supported for backward compatibility.
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
/// Modern stateless MCP protocol revision (`M2-3`).
pub const MCP_MODERN_PROTOCOL_VERSION: &str = "2026-07-28";
/// Supported MCP protocol versions in descending preference order.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] =
    &[MCP_MODERN_PROTOCOL_VERSION, MCP_PROTOCOL_VERSION];
/// Per-request metadata key carrying the active protocol revision in MCP `2026-07-28`.
pub const META_PROTOCOL_VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";

/// Explicit protocol era selected per request (never inferred lexicographically).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolEra {
    Legacy20250326,
    Modern20260728,
}

impl ProtocolEra {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Legacy20250326 => MCP_PROTOCOL_VERSION,
            Self::Modern20260728 => MCP_MODERN_PROTOCOL_VERSION,
        }
    }

    pub const fn supports_output_schema(self) -> bool {
        matches!(self, Self::Modern20260728)
    }
}

/// Builds an `UnsupportedProtocolVersionError` JSON-RPC error naming supported versions without
/// claiming negotiation of a higher version.
pub(crate) fn unsupported_protocol_version_error(
    req_id: &Value,
    requested: Option<&str>,
    hint: Option<&str>,
) -> Value {
    let ver_desc = requested
        .map(|v| format!("'{v}'"))
        .unwrap_or_else(|| "<missing>".to_string());
    let supported_str = SUPPORTED_PROTOCOL_VERSIONS.join(", ");
    let mut msg = format!(
        "UnsupportedProtocolVersionError: unsupported MCP protocol version {ver_desc}; supportedVersions: [{supported_str}]"
    );
    if let Some(h) = hint {
        msg.push_str("; ");
        msg.push_str(h);
    }
    let mut data = json!({
        "error": "UnsupportedProtocolVersionError",
        "supportedVersions": SUPPORTED_PROTOCOL_VERSIONS,
    });
    if let Some(req) = requested {
        if let Some(obj) = data.as_object_mut() {
            obj.insert("requestedVersion".to_string(), json!(req));
        }
    }
    json_rpc_error_with_data(req_id.clone(), -32602, &msg, data)
}

pub(crate) fn handle_server_discover(
    ctrl: &mut SessionControlState,
    req_id: &Value,
    params: &Value,
) -> Value {
    if let Err((code, msg)) = validate_discovery_params(params) {
        return json_rpc_error_value(req_id.clone(), code, &msg);
    }
    if let Some(sv) = params.get("supportedVersions") {
        let Some(arr) = sv.as_array() else {
            return json_rpc_error_value(
                req_id.clone(),
                -32602,
                "invalid supportedVersions: expected string array",
            );
        };
        let mut parsed = Vec::with_capacity(arr.len());
        for item in arr {
            let Some(s) = item.as_str() else {
                return json_rpc_error_value(
                    req_id.clone(),
                    -32602,
                    "invalid supportedVersions entry: expected string",
                );
            };
            parsed.push(s);
        }
        if !parsed.is_empty()
            && !parsed
                .iter()
                .any(|v| SUPPORTED_PROTOCOL_VERSIONS.contains(v))
        {
            return unsupported_protocol_version_error(
                req_id,
                parsed.first().copied(),
                Some("no common protocol version in server/discover"),
            );
        }
    }

    // `clientInfo` is strictly unprivileged audit metadata; never grant capabilities/scope from it.
    if ctrl.client_name == "unknown" {
        if let Some(name) = extract_sanitized_client_name(params) {
            ctrl.client_name = name;
        }
    }
    ctrl.discovery_seen = true;
    ctrl.client_supports_mcp_apps = ctrl.mcp_apps_enabled && client_advertises_mcp_apps(params);

    let mut capabilities = json!({
        "tools": { "listChanged": false },
        "resources": { "listChanged": false },
        "prompts": { "listChanged": false },
        "completions": {},
        "logging": {},
        "subscriptions": {},
        "experimental": {
            "edge_description": true,
            "max_edge_description_bytes": p2a_schema::MAX_EDGE_DESCRIPTION_BYTES
        }
    });
    if ctrl.client_supports_mcp_apps {
        if let Some(obj) = capabilities.as_object_mut() {
            obj.insert(
                "extensions".to_string(),
                json!({
                    MCP_APPS_EXTENSION_ID: {
                        "mimeTypes": [MCP_APP_MIME_TYPE]
                    }
                }),
            );
        }
    }

    let val = json!({
        "supportedVersions": SUPPORTED_PROTOCOL_VERSIONS,
        "serverInfo": {
            "name": "prompt2aws-mcp",
            "version": env!("CARGO_PKG_VERSION")
        },
        "capabilities": capabilities
    });
    match format_rpc_reply_value(req_id, val) {
        Ok(v) => v,
        Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
    }
}

pub(crate) fn handle_legacy_initialize(
    ctrl: &mut SessionControlState,
    req_id: &Value,
    params: &Value,
) -> Value {
    if ctrl.lifecycle != SessionLifecycleState::Uninitialized {
        return json_rpc_error_value(
            req_id.clone(),
            -32600,
            "invalid request: MCP session already initialized",
        );
    }
    if let Err((code, msg)) = validate_discovery_params(params) {
        return json_rpc_error_value(req_id.clone(), code, &msg);
    }
    match params.get("protocolVersion") {
        None | Some(Value::Null) => {}
        Some(Value::String(client_ver)) => {
            if !is_valid_version_token(client_ver) {
                return json_rpc_error_value(
                    req_id.clone(),
                    -32602,
                    "invalid MCP protocolVersion format during initialize negotiation",
                );
            }
            if client_ver != MCP_PROTOCOL_VERSION {
                return unsupported_protocol_version_error(
                    req_id,
                    Some(client_ver),
                    Some("legacy initialize negotiates 2025-03-26; modern 2026-07-28 uses server/discover"),
                );
            }
        }
        Some(_) => {
            return json_rpc_error_value(
                req_id.clone(),
                -32602,
                "invalid MCP protocolVersion type during initialize negotiation",
            );
        }
    }

    if let Some(name) = extract_sanitized_client_name(params) {
        ctrl.client_name = name;
    }
    ctrl.lifecycle = SessionLifecycleState::Initializing;
    ctrl.client_supports_mcp_apps = ctrl.mcp_apps_enabled && client_advertises_mcp_apps(params);
    let mut capabilities = json!({
        "tools": { "listChanged": false },
        "resources": { "subscribe": true, "listChanged": false },
        "prompts": { "listChanged": false },
        "completions": {},
        "logging": {},
        "experimental": {
            "edge_description": true,
            "max_edge_description_bytes": p2a_schema::MAX_EDGE_DESCRIPTION_BYTES
        }
    });
    if ctrl.client_supports_mcp_apps {
        if let Some(obj) = capabilities.as_object_mut() {
            obj.insert(
                "extensions".to_string(),
                json!({
                    MCP_APPS_EXTENSION_ID: {
                        "mimeTypes": [MCP_APP_MIME_TYPE]
                    }
                }),
            );
        }
    }
    let val = json!({
        "protocolVersion": MCP_PROTOCOL_VERSION,
        "serverInfo": {
            "name": "prompt2aws-mcp",
            "version": env!("CARGO_PKG_VERSION")
        },
        "capabilities": capabilities
    });
    match format_rpc_reply_value(req_id, val) {
        Ok(v) => v,
        Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
    }
}

pub(crate) fn resolve_request_era(
    ctrl: &SessionControlState,
    req_id: &Value,
    params: &Value,
) -> Result<ProtocolEra, Value> {
    if let Some(meta_val) = params.get("_meta") {
        let Some(meta_obj) = meta_val.as_object() else {
            return Err(json_rpc_error_value(
                req_id.clone(),
                -32602,
                "invalid params._meta: expected JSON object",
            ));
        };
        if let Some(ver_val) = meta_obj.get(META_PROTOCOL_VERSION_KEY) {
            let Some(ver_str) = ver_val.as_str() else {
                return Err(unsupported_protocol_version_error(
                    req_id,
                    None,
                    Some(
                        "params._meta['io.modelcontextprotocol/protocolVersion'] must be a string",
                    ),
                ));
            };
            return match ver_str {
                MCP_MODERN_PROTOCOL_VERSION => Ok(ProtocolEra::Modern20260728),
                MCP_PROTOCOL_VERSION => {
                    if ctrl.lifecycle == SessionLifecycleState::Ready {
                        Ok(ProtocolEra::Legacy20250326)
                    } else {
                        Err(json_rpc_error_value(
                            req_id.clone(),
                            -32600,
                            "invalid request: legacy 2025-03-26 session not initialized (send initialize + notifications/initialized)",
                        ))
                    }
                }
                other => Err(unsupported_protocol_version_error(
                    req_id,
                    Some(other),
                    None,
                )),
            };
        }
    }

    if ctrl.lifecycle == SessionLifecycleState::Ready {
        return Ok(ProtocolEra::Legacy20250326);
    }
    if ctrl.discovery_seen {
        return Err(unsupported_protocol_version_error(
            req_id,
            None,
            Some("modern 2026-07-28 requests require params._meta['io.modelcontextprotocol/protocolVersion']"),
        ));
    }
    Err(json_rpc_error_value(
        req_id.clone(),
        -32600,
        "invalid request: session not initialized (send initialize + notifications/initialized, or pass _meta['io.modelcontextprotocol/protocolVersion']='2026-07-28')",
    ))
}

/// Validates stateless modern `2026-07-28` request metadata for HTTP `/mcp` (`ADR-020` §1.2).
pub(crate) fn resolve_modern_stateless_era(req_id: &Value, params: &Value) -> Result<(), Value> {
    let Some(meta_val) = params.get("_meta") else {
        return Err(unsupported_protocol_version_error(
            req_id,
            None,
            Some("modern 2026-07-28 HTTP /mcp requires params._meta['io.modelcontextprotocol/protocolVersion']"),
        ));
    };
    let Some(meta_obj) = meta_val.as_object() else {
        return Err(json_rpc_error_value(
            req_id.clone(),
            -32602,
            "invalid params._meta: expected JSON object",
        ));
    };
    let Some(ver_val) = meta_obj.get(META_PROTOCOL_VERSION_KEY) else {
        return Err(unsupported_protocol_version_error(
            req_id,
            None,
            Some("modern 2026-07-28 HTTP /mcp requires params._meta['io.modelcontextprotocol/protocolVersion']"),
        ));
    };
    let Some(ver_str) = ver_val.as_str() else {
        return Err(unsupported_protocol_version_error(
            req_id,
            None,
            Some("params._meta['io.modelcontextprotocol/protocolVersion'] must be a string"),
        ));
    };
    if ver_str == MCP_MODERN_PROTOCOL_VERSION {
        Ok(())
    } else {
        Err(unsupported_protocol_version_error(
            req_id,
            Some(ver_str),
            Some("modern Streamable HTTP /mcp supports strictly 2026-07-28"),
        ))
    }
}

fn validate_discovery_params(params: &Value) -> Result<(), (i32, String)> {
    if let Some(info) = params.get("clientInfo") {
        if !info.is_object() {
            return Err((
                -32602,
                "invalid clientInfo: expected JSON object".to_string(),
            ));
        }
    }
    if let Some(caps) = params.get("clientCapabilities") {
        if !caps.is_object() {
            return Err((
                -32602,
                "invalid clientCapabilities: expected JSON object".to_string(),
            ));
        }
    }
    Ok(())
}

fn extract_sanitized_client_name(params: &Value) -> Option<String> {
    let raw = params
        .get("clientInfo")
        .and_then(|c| c.get("name"))
        .and_then(Value::as_str)?;
    let sanitized: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(48)
        .collect();
    (!sanitized.is_empty()).then_some(sanitized)
}

fn is_valid_version_token(ver: &str) -> bool {
    !ver.is_empty()
        && ver.len() <= 32
        && ver
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
}
