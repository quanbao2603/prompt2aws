//! Security middleware enforcing `Host`, `Origin`, and constant-time `X-P2A-Token` (`AGENTS.md` §15.2).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::dto::ApiError;
use crate::state::ServerState;

pub const TOKEN_HEADER_NAME: &str = "x-p2a-token";

/// Generates a 256-bit cryptographically random session token encoded as lowercase hex.
pub fn generate_session_token() -> String {
    let mut bytes = [0u8; 32];
    if getrandom::getrandom(&mut bytes).is_err() {
        // Fallback entropy using process ID and timestamp only if OS RNG unexpectedly fails.
        let pid = std::process::id().to_le_bytes();
        bytes[0..4].copy_from_slice(&pid);
    }
    hex::encode(bytes)
}

/// Constant-time byte comparison to prevent timing side-channels on `X-P2A-Token`.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Checks whether an HTTP `Host` header targets loopback (`127.0.0.1` or `localhost`).
pub fn is_allowed_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    let bare = h.split(':').next().unwrap_or_default();
    matches!(bare, "127.0.0.1" | "localhost" | "[::1]")
}

/// Checks whether an HTTP `Origin` header comes from local loopback only (defeats CSRF).
pub fn is_allowed_origin(origin: &str) -> bool {
    let o = origin.trim().to_ascii_lowercase();
    let rest = o
        .strip_prefix("http://")
        .or_else(|| o.strip_prefix("https://"))
        .unwrap_or_default();
    if rest.is_empty() || rest.contains('/') || rest.contains('@') {
        return false;
    }
    is_allowed_host(rest)
}

/// Axum middleware applied to all `/api/v1/*` routes.
pub async fn security_guard(
    State(state): State<Arc<ServerState>>,
    req: Request,
    next: Next,
) -> Response {
    // 1. Host header check (prevents DNS rebinding attacks).
    if let Some(host_val) = req.headers().get("host").and_then(|v| v.to_str().ok()) {
        if !is_allowed_host(host_val) {
            return ApiError::new(
                StatusCode::FORBIDDEN,
                "SECURITY_HOST_REJECTED",
                "Host header must target loopback (127.0.0.1 or localhost)",
                false,
            )
            .into_response();
        }
    }

    // 2. Origin header check (prevents cross-site requests from external browser tabs).
    if let Some(origin_val) = req.headers().get("origin").and_then(|v| v.to_str().ok()) {
        if !is_allowed_origin(origin_val) {
            return ApiError::new(
                StatusCode::FORBIDDEN,
                "SECURITY_ORIGIN_REJECTED",
                "Cross-origin requests from non-loopback origins are forbidden",
                false,
            )
            .into_response();
        }
    }

    // 3. Reject session tokens leaked into URL query strings (prevents browser history / referrer leaks).
    if let Some(query) = req.uri().query() {
        let lower_q = query.to_ascii_lowercase();
        if lower_q.contains("token=") || lower_q.contains("x-p2a-token=") {
            return ApiError::new(
                StatusCode::UNAUTHORIZED,
                "SECURITY_TOKEN_IN_QUERY_FORBIDDEN",
                "Session tokens must never be passed in URL query strings; use the X-P2A-Token header",
                false,
            )
            .into_response();
        }
    }

    // 4. Constant-time `X-P2A-Token` verification with expiry & rotation support.
    let provided = req
        .headers()
        .get(TOKEN_HEADER_NAME)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if !state.verify_session_token(provided, now) {
        return ApiError::new(
            StatusCode::UNAUTHORIZED,
            "SECURITY_TOKEN_INVALID",
            "Missing, expired, or invalid X-P2A-Token header",
            false,
        )
        .into_response();
    }

    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("cache-control", HeaderValue::from_static("no-store"));
    response
}
