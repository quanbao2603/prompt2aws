//! `WebUser`-only Streamable HTTP MCP token onboarding & rotation endpoints (`W-P0-8`, `M-P0-3`).
//!
//! Strictly mounted under `security_guard` (`X-P2A-Token` + `Host`/`Origin`, rejecting
//! `Authorization` and `X-P2A-Mcp-Token`). Every response forces `Cache-Control: no-store`
//! and never logs or audits raw tokens or token hashes.

use axum::extract::State;
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::routes::unix_now_secs;
use crate::state::McpBridgeState;

const MCP_HTTP_PROTOCOL_VERSION: &str = "2026-07-28";

fn resolve_mcp_endpoint_url(headers: &HeaderMap, mcp_bridge: &McpBridgeState) -> String {
    if let Some(host_val) = headers.get("host").and_then(|v| v.to_str().ok()) {
        let trimmed = host_val.trim();
        if !trimmed.is_empty() && trimmed.contains(':') {
            return format!("http://{trimmed}/mcp");
        }
    }
    format!("http://127.0.0.1:{}/mcp", mcp_bridge.bound_port())
}

fn with_no_store_json(status: StatusCode, payload: serde_json::Value) -> Response {
    let mut resp = (status, Json(payload)).into_response();
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

/// `GET /api/v1/mcp/token` — Returns active RAM-only `mcp_http_token` metadata only when
/// explicitly requested by an authenticated `WebUser`.
pub async fn get_mcp_token_handler(
    State(mcp_bridge): State<McpBridgeState>,
    headers: HeaderMap,
) -> Response {
    let now = unix_now_secs();
    let Some(snap) = mcp_bridge.mcp_http_token_snapshot(now) else {
        return with_no_store_json(
            StatusCode::OK,
            serde_json::json!({
                "api_version": API_CONTRACT_VERSION,
                "enabled": false,
                "protocol_version": MCP_HTTP_PROTOCOL_VERSION,
                "endpoint_url": serde_json::Value::Null,
                "token": serde_json::Value::Null,
                "expires_at_epoch_secs": serde_json::Value::Null,
                "grace_expires_at_epoch_secs": serde_json::Value::Null,
                "mcp_apps_enabled": false,
                "token_source": serde_json::Value::Null
            }),
        );
    };

    let endpoint_url = resolve_mcp_endpoint_url(&headers, &mcp_bridge);
    with_no_store_json(
        StatusCode::OK,
        serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "enabled": true,
            "protocol_version": MCP_HTTP_PROTOCOL_VERSION,
            "endpoint_url": endpoint_url,
            "token": snap.token,
            "expires_at_epoch_secs": snap.expires_at_epoch_secs,
            "grace_expires_at_epoch_secs": snap.grace_expires_at_epoch_secs,
            "mcp_apps_enabled": mcp_bridge.is_mcp_apps_enabled(),
            "token_source": snap.source
        }),
    )
}

/// `POST /api/v1/mcp/token/rotate` — Canonical single rotation endpoint generating a fresh
/// 256-bit CSPRNG `mcp_http_token` in RAM with a 300s grace window for the previous token.
pub async fn rotate_mcp_token_handler(
    State(mcp_bridge): State<McpBridgeState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if !mcp_bridge.is_mcp_http_enabled() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "MCP_HTTP_DISABLED",
            "Streamable HTTP /mcp is not enabled (--enable-mcp-http)",
            false,
        ));
    }
    let now = unix_now_secs();
    let snap = mcp_bridge
        .rotate_mcp_http_token_csprng(now)
        .map_err(|err| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "SECURITY_RNG_ERROR",
                err,
                false,
            )
        })?;
    let endpoint_url = resolve_mcp_endpoint_url(&headers, &mcp_bridge);
    Ok(with_no_store_json(
        StatusCode::OK,
        serde_json::json!({
            "api_version": API_CONTRACT_VERSION,
            "enabled": true,
            "protocol_version": MCP_HTTP_PROTOCOL_VERSION,
            "endpoint_url": endpoint_url,
            "token": snap.token,
            "expires_at_epoch_secs": snap.expires_at_epoch_secs,
            "grace_expires_at_epoch_secs": snap.grace_expires_at_epoch_secs,
            "mcp_apps_enabled": mcp_bridge.is_mcp_apps_enabled(),
            "token_source": snap.source
        }),
    ))
}
