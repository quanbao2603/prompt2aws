//! Dual-era MCP protocol handling: modern `2026-07-28` (`server/discover` + stateless `_meta`)
//! and legacy `2025-06-18` / `2025-03-26` (`initialize` + `notifications/initialized`) (`M-P0-1`).

use serde_json::{json, Value};

use crate::protocol::budget::format_rpc_reply_value;
use crate::protocol::mcp_apps::{
    client_advertises_antigravity_ui_for_era, client_advertises_mcp_apps_for_era,
    ANTIGRAVITY_UI_EXTENSION_ID, MCP_APPS_EXTENSION_ID, MCP_APP_MIME_TYPE,
};
use crate::protocol::rpc_framing::{json_rpc_error_value, json_rpc_error_with_data};
use crate::protocol::{SessionControlState, SessionLifecycleState};

/// Legacy stateful MCP protocol revision supported for backward compatibility.
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
/// Legacy stateful MCP `initialize` revision (`M-P0-1`, supports `outputSchema` / `structuredContent`).
pub const MCP_INITIALIZE_2025_06_18: &str = "2025-06-18";
/// Modern stateless MCP protocol revision (`M2-3`).
pub const MCP_MODERN_PROTOCOL_VERSION: &str = "2026-07-28";
/// Supported modern stateless MCP protocol versions (`server/discover` and `_meta`).
pub const SUPPORTED_MODERN_PROTOCOL_VERSIONS: &[&str] = &[MCP_MODERN_PROTOCOL_VERSION];
/// Supported legacy stateful `initialize` protocol versions in descending preference order.
pub const SUPPORTED_INITIALIZE_VERSIONS: &[&str] =
    &[MCP_INITIALIZE_2025_06_18, MCP_PROTOCOL_VERSION];
/// Supported modern MCP protocol versions advertised by `server/discover`.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = SUPPORTED_MODERN_PROTOCOL_VERSIONS;
/// Per-request metadata key carrying the active protocol revision in MCP `2026-07-28`.
pub const META_PROTOCOL_VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
/// Per-request metadata key carrying untrusted client identity in MCP `2026-07-28`.
pub const META_CLIENT_INFO_KEY: &str = "io.modelcontextprotocol/clientInfo";
/// Per-request metadata key carrying client capabilities in MCP `2026-07-28`.
pub const META_CLIENT_CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
/// Response metadata key carrying server identity in `server/discover` (`2026-07-28`).
pub const META_SERVER_INFO_KEY: &str = "io.modelcontextprotocol/serverInfo";
/// Correlation metadata key carrying `subscriptions/listen` request ID (`M-P0-5`).
pub const META_SUBSCRIPTION_ID_KEY: &str = "io.modelcontextprotocol/subscriptionId";

/// Explicit protocol era selected per request (never inferred lexicographically).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolEra {
    Legacy20250326,
    Initialize20250618,
    Modern20260728,
}

impl ProtocolEra {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Legacy20250326 => MCP_PROTOCOL_VERSION,
            Self::Initialize20250618 => MCP_INITIALIZE_2025_06_18,
            Self::Modern20260728 => MCP_MODERN_PROTOCOL_VERSION,
        }
    }

    pub const fn supports_output_schema(self) -> bool {
        matches!(self, Self::Modern20260728 | Self::Initialize20250618)
    }

    pub const fn is_legacy_session_era(self) -> bool {
        matches!(self, Self::Legacy20250326 | Self::Initialize20250618)
    }
}

/// Builds an `UnsupportedProtocolVersionError` JSON-RPC error (`-32022`) listing modern
/// supported versions without claiming negotiation of an unsupported version.
pub(crate) fn unsupported_protocol_version_error(
    req_id: &Value,
    requested: Option<&str>,
    hint: Option<&str>,
) -> Value {
    let ver_desc = requested
        .map(|v| format!("'{v}'"))
        .unwrap_or_else(|| "<missing>".to_string());
    let supported_str = SUPPORTED_MODERN_PROTOCOL_VERSIONS.join(", ");
    let mut msg = format!(
        "UnsupportedProtocolVersionError: unsupported MCP protocol version {ver_desc}; supported: [{supported_str}]"
    );
    if let Some(h) = hint {
        msg.push_str("; ");
        msg.push_str(h);
    }
    let mut data = json!({
        "error": "UnsupportedProtocolVersionError",
        "supported": SUPPORTED_MODERN_PROTOCOL_VERSIONS,
    });
    if let Some(req) = requested {
        if let Some(obj) = data.as_object_mut() {
            obj.insert("requested".to_string(), json!(req));
        }
    }
    json_rpc_error_with_data(req_id.clone(), -32022, &msg, data)
}

pub(crate) fn handle_server_discover(
    ctrl: &mut SessionControlState,
    req_id: &Value,
    params: &Value,
) -> Value {
    if let Err(err_reply) = validate_modern_meta(req_id, params, false) {
        return err_reply;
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
                .any(|v| SUPPORTED_MODERN_PROTOCOL_VERSIONS.contains(v))
        {
            return unsupported_protocol_version_error(
                req_id,
                parsed.first().copied(),
                Some("no common protocol version in server/discover"),
            );
        }
    }

    // Modern requests are stateless: never cache clientInfo or UI capability across requests.
    ctrl.discovery_seen = true;
    let apps_active = ctrl.mcp_apps_enabled
        && client_advertises_mcp_apps_for_era(ProtocolEra::Modern20260728, params);
    let agy_ui_active = ctrl.mcp_apps_enabled
        && client_advertises_antigravity_ui_for_era(ProtocolEra::Modern20260728, params);

    let mut capabilities = json!({
        "tools": { "listChanged": true },
        "resources": { "listChanged": true },
        "prompts": { "listChanged": false },
        "completions": {},
        "subscriptions": {},
        "experimental": {
            "edge_description": true,
            "max_edge_description_bytes": p2a_schema::MAX_EDGE_DESCRIPTION_BYTES
        }
    });
    if apps_active || agy_ui_active {
        let mut exts = serde_json::Map::new();
        if apps_active {
            exts.insert(
                MCP_APPS_EXTENSION_ID.to_string(),
                json!({ "mimeTypes": [MCP_APP_MIME_TYPE] }),
            );
        }
        if agy_ui_active {
            exts.insert(
                ANTIGRAVITY_UI_EXTENSION_ID.to_string(),
                json!({ "displayModes": ["aux_pane"] }),
            );
        }
        if let Some(obj) = capabilities.as_object_mut() {
            obj.insert("extensions".to_string(), Value::Object(exts));
        }
    }

    let val = json!({
        "resultType": "complete",
        "supportedVersions": SUPPORTED_MODERN_PROTOCOL_VERSIONS,
        "capabilities": capabilities,
        "_meta": {
            META_SERVER_INFO_KEY: {
                "name": "prompt2aws-mcp",
                "version": env!("CARGO_PKG_VERSION")
            }
        }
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
    if let Err((code, msg)) = validate_legacy_initialize_params(params) {
        return json_rpc_error_value(req_id.clone(), code, &msg);
    }
    let negotiated_era = match params.get("protocolVersion") {
        None | Some(Value::Null) => ProtocolEra::Initialize20250618,
        Some(Value::String(client_ver)) => {
            if !is_valid_version_token(client_ver) {
                return json_rpc_error_value(
                    req_id.clone(),
                    -32602,
                    "invalid MCP protocolVersion format during initialize negotiation",
                );
            }
            if client_ver == MCP_PROTOCOL_VERSION {
                ProtocolEra::Legacy20250326
            } else {
                // Negotiate `2025-06-18` (including graceful downgrade for unsupported valid tokens).
                ProtocolEra::Initialize20250618
            }
        }
        Some(_) => {
            return json_rpc_error_value(
                req_id.clone(),
                -32602,
                "invalid MCP protocolVersion type during initialize negotiation",
            );
        }
    };

    if let Some(name) = extract_sanitized_client_name(params.get("clientInfo")) {
        ctrl.client_name = name;
    }
    ctrl.negotiated_initialize_era = negotiated_era;
    ctrl.lifecycle = SessionLifecycleState::Initializing;
    ctrl.client_supports_mcp_apps =
        ctrl.mcp_apps_enabled && client_advertises_mcp_apps_for_era(negotiated_era, params);
    let agy_ui_active =
        ctrl.mcp_apps_enabled && client_advertises_antigravity_ui_for_era(negotiated_era, params);
    ctrl.client_supports_antigravity_ui = agy_ui_active;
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
    if ctrl.client_supports_mcp_apps || agy_ui_active {
        let mut exts = serde_json::Map::new();
        if ctrl.client_supports_mcp_apps {
            exts.insert(
                MCP_APPS_EXTENSION_ID.to_string(),
                json!({ "mimeTypes": [MCP_APP_MIME_TYPE] }),
            );
        }
        if agy_ui_active {
            exts.insert(
                ANTIGRAVITY_UI_EXTENSION_ID.to_string(),
                json!({ "displayModes": ["aux_pane"] }),
            );
        }
        if let Some(obj) = capabilities.as_object_mut() {
            obj.insert("extensions".to_string(), Value::Object(exts));
        }
    }
    let val = json!({
        "protocolVersion": negotiated_era.as_str(),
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
    if params.get("_meta").is_some() {
        let has_ver = params
            .get("_meta")
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key(META_PROTOCOL_VERSION_KEY));
        if has_ver {
            validate_modern_meta(req_id, params, true)?;
            return Ok(ProtocolEra::Modern20260728);
        }
        validate_modern_meta(req_id, params, false)?;
    }

    if ctrl.lifecycle == SessionLifecycleState::Ready {
        return Ok(ctrl.negotiated_initialize_era);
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
    validate_modern_meta(req_id, params, true)
}

fn validate_modern_meta(
    req_id: &Value,
    params: &Value,
    require_version: bool,
) -> Result<(), Value> {
    let Some(meta_val) = params.get("_meta") else {
        return if require_version {
            Err(unsupported_protocol_version_error(
                req_id,
                None,
                Some("modern 2026-07-28 requests require params._meta['io.modelcontextprotocol/protocolVersion']"),
            ))
        } else {
            Ok(())
        };
    };
    let Some(meta_obj) = meta_val.as_object() else {
        return Err(json_rpc_error_value(
            req_id.clone(),
            -32602,
            "invalid params._meta: expected JSON object",
        ));
    };
    if let Some(info) = meta_obj.get(META_CLIENT_INFO_KEY) {
        if !info.is_object() {
            return Err(json_rpc_error_value(
                req_id.clone(),
                -32602,
                "invalid params._meta['io.modelcontextprotocol/clientInfo']: expected JSON object",
            ));
        }
    }
    if let Some(caps) = meta_obj.get(META_CLIENT_CAPABILITIES_KEY) {
        if !caps.is_object() {
            return Err(json_rpc_error_value(
                req_id.clone(),
                -32602,
                "invalid params._meta['io.modelcontextprotocol/clientCapabilities']: expected JSON object",
            ));
        }
    }
    match meta_obj.get(META_PROTOCOL_VERSION_KEY) {
        None => {
            if require_version {
                Err(unsupported_protocol_version_error(
                    req_id,
                    None,
                    Some("modern 2026-07-28 requests require params._meta['io.modelcontextprotocol/protocolVersion']"),
                ))
            } else {
                Ok(())
            }
        }
        Some(ver_val) => {
            let Some(ver_str) = ver_val.as_str() else {
                return Err(unsupported_protocol_version_error(
                    req_id,
                    None,
                    Some(
                        "params._meta['io.modelcontextprotocol/protocolVersion'] must be a string",
                    ),
                ));
            };
            if ver_str == MCP_MODERN_PROTOCOL_VERSION {
                Ok(())
            } else {
                Err(unsupported_protocol_version_error(
                    req_id,
                    Some(ver_str),
                    Some("modern requests support strictly 2026-07-28"),
                ))
            }
        }
    }
}

fn validate_legacy_initialize_params(params: &Value) -> Result<(), (i32, String)> {
    if let Some(info) = params.get("clientInfo") {
        if !info.is_object() {
            return Err((
                -32602,
                "invalid clientInfo: expected JSON object".to_string(),
            ));
        }
    }
    if let Some(caps) = params.get("capabilities") {
        if !caps.is_object() {
            return Err((
                -32602,
                "invalid capabilities: expected JSON object".to_string(),
            ));
        }
    }
    Ok(())
}

pub(crate) fn extract_modern_client_name(params: &Value) -> Option<String> {
    let info = params.get("_meta")?.get(META_CLIENT_INFO_KEY);
    extract_sanitized_client_name(info)
}

fn extract_sanitized_client_name(info: Option<&Value>) -> Option<String> {
    let raw = info?.get("name").and_then(Value::as_str)?;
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
