//! Security middleware enforcing `Host`, `Origin`, and constant-time `X-P2A-Token` (`AGENTS.md` §15.2).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::dto::ApiError;
use crate::state::{ServerState, SessionTokenCheck};

pub const TOKEN_HEADER_NAME: &str = "x-p2a-token";
pub const MCP_TOKEN_HEADER_NAME: &str = "x-p2a-mcp-token";
pub const ROTATED_TOKEN_HEADER_NAME: &str = "x-p2a-session-rotated";
pub const ROTATED_TOKEN_WIRE_NAME: &str = "X-P2A-Session-Rotated";

/// Generates a 256-bit cryptographically random session token encoded as lowercase hex.
///
/// Hard-fails if the OS CSPRNG is unavailable — zero predictable fallback (`P0-1`, `P0-4`).
pub fn generate_session_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|err| format!("OS CSPRNG failed while generating local session token: {err}"))?;
    Ok(hex::encode(bytes))
}

/// Generates a dedicated 256-bit cryptographically random `mcp_http_token` encoded as lowercase hex.
///
/// Strictly isolated from `WebUser` `session_token`; hard-fails on OS CSPRNG unavailability (`ADR-020`).
pub fn generate_mcp_http_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|err| format!("OS CSPRNG failed while generating MCP HTTP token: {err}"))?;
    Ok(hex::encode(bytes))
}

/// Generates a 128-bit cryptographically random nonce encoded as lowercase hex.
pub fn generate_random_nonce() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|err| format!("OS CSPRNG failed while generating approval nonce: {err}"))?;
    Ok(hex::encode(bytes))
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

/// Checks whether an HTTP `Host` header (RFC 3986 authority `host [ ":" port ]`)
/// targets local loopback (`127.0.0.1`, `localhost`, or `[::1]`).
pub fn is_allowed_host(host: &str) -> bool {
    let trimmed = host.trim();
    if trimmed.is_empty()
        || trimmed.bytes().any(|b| b <= 0x20 || b == 0x7f)
        || trimmed.contains(['/', '\\', '@', '?', '#'])
    {
        return false;
    }

    let lower = trimmed.to_ascii_lowercase();
    let (host_part, port_part) = if let Some(rest) = lower.strip_prefix('[') {
        let Some((bracketed, after)) = rest.split_once(']') else {
            return false;
        };
        let port_opt = if after.is_empty() {
            None
        } else if let Some(p) = after.strip_prefix(':') {
            Some(p)
        } else {
            return false;
        };
        (format!("[{bracketed}]"), port_opt)
    } else if let Some((h, p)) = lower.split_once(':') {
        // Unbracketed authority cannot contain more than one colon.
        if p.contains(':') {
            return false;
        }
        (h.to_string(), Some(p))
    } else {
        (lower, None)
    };

    if let Some(port_str) = port_part {
        if port_str.is_empty()
            || !port_str.bytes().all(|b| b.is_ascii_digit())
            || port_str.parse::<u16>().is_err()
        {
            return false;
        }
    }

    matches!(host_part.as_str(), "127.0.0.1" | "localhost" | "[::1]")
}

/// Checks whether an HTTP `Origin` header comes from local loopback only (defeats CSRF).
pub fn is_allowed_origin(origin: &str) -> bool {
    let trimmed = origin.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
        .unwrap_or_default();
    if rest.is_empty() || rest.contains(['/', '\\', '@', '?', '#']) {
        return false;
    }
    is_allowed_host(rest)
}

/// Enforces mandatory loopback `Host` header and optional loopback `Origin` header,
/// rejecting missing `Host`, duplicate `Host`, non-UTF-8 bytes, or non-loopback authorities with `403`.
fn validate_host_and_origin(headers: &HeaderMap) -> Result<(), ApiError> {
    let mut host_iter = headers.get_all(header::HOST).iter();
    let Some(raw_host) = host_iter.next() else {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "SECURITY_HOST_MISSING",
            "Host header is required and must target loopback (127.0.0.1, localhost, or [::1])",
            false,
        ));
    };
    if host_iter.next().is_some() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "SECURITY_HOST_REJECTED",
            "Multiple Host headers are forbidden",
            false,
        ));
    }
    let Ok(host_val) = raw_host.to_str() else {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "SECURITY_HOST_REJECTED",
            "Host header contains non-UTF-8 bytes",
            false,
        ));
    };
    if !is_allowed_host(host_val) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "SECURITY_HOST_REJECTED",
            "Host header must target loopback (127.0.0.1, localhost, or [::1])",
            false,
        ));
    }

    for raw_origin in headers.get_all(header::ORIGIN) {
        let Ok(origin_val) = raw_origin.to_str() else {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "SECURITY_ORIGIN_REJECTED",
                "Origin header contains non-UTF-8 bytes",
                false,
            ));
        };
        if !is_allowed_origin(origin_val) {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "SECURITY_ORIGIN_REJECTED",
                "Cross-origin requests from non-loopback origins are forbidden",
                false,
            ));
        }
    }

    Ok(())
}

/// Axum middleware enforcing `Host` and `Origin` loopback validation without requiring `X-P2A-Token`.
///
/// Applied to `/` (`index_bootstrap_handler`) and all static/fallback routes so DNS rebinding
/// cannot read `window.__P2A_BOOTSTRAP__.token` (`P0-4`).
pub async fn host_guard(req: Request, next: Next) -> Response {
    if let Err(err) = validate_host_and_origin(req.headers()) {
        return err.into_response();
    }
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    response
}

/// Axum middleware applied to all `/api/v1/*` routes.
pub async fn security_guard(
    State(state): State<Arc<ServerState>>,
    req: Request,
    next: Next,
) -> Response {
    // 1 & 2. Host + Origin header validation (prevents DNS rebinding & cross-origin CSRF).
    if let Err(err) = validate_host_and_origin(req.headers()) {
        return err.into_response();
    }

    // 3. Reject tokens leaked into URL query strings or MCP credentials sent to Web API routes.
    if let Some(query) = req.uri().query() {
        let lower_q = query.to_ascii_lowercase();
        if lower_q.contains("token=")
            || lower_q.contains("x-p2a-token=")
            || lower_q.contains("x-p2a-mcp-token=")
            || lower_q.contains("mcp_token=")
            || lower_q.contains("access_token=")
        {
            return ApiError::new(
                StatusCode::UNAUTHORIZED,
                "SECURITY_TOKEN_IN_QUERY_FORBIDDEN",
                "Session tokens must never be passed in URL query strings; use the X-P2A-Token header",
                false,
            )
            .into_response();
        }
    }
    if req.headers().contains_key(MCP_TOKEN_HEADER_NAME)
        || req.headers().contains_key(header::AUTHORIZATION)
    {
        return ApiError::new(
            StatusCode::UNAUTHORIZED,
            "SECURITY_MCP_TOKEN_FORBIDDEN_ON_WEB",
            "MCP HTTP credentials are not accepted on Web Canvas /api/v1 routes; use X-P2A-Token",
            false,
        )
        .into_response();
    }

    // 4. Constant-time `X-P2A-Token` verification with expiry & rotation support.
    let provided = match req.headers().get(TOKEN_HEADER_NAME) {
        Some(raw) => match raw.to_str() {
            Ok(s) => s,
            Err(_) => {
                return ApiError::new(
                    StatusCode::UNAUTHORIZED,
                    "SECURITY_TOKEN_INVALID",
                    "X-P2A-Token header contains invalid bytes",
                    false,
                )
                .into_response();
            }
        },
        None => "",
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let rotated_token = match state.verify_session_token_with_kind(provided, now) {
        SessionTokenCheck::Invalid => {
            return ApiError::new(
                StatusCode::UNAUTHORIZED,
                "SECURITY_TOKEN_INVALID",
                "Missing, expired, or invalid X-P2A-Token header",
                false,
            )
            .into_response();
        }
        SessionTokenCheck::Active { near_expiry: false } => None,
        SessionTokenCheck::Active { near_expiry: true } => {
            match state.maybe_rotate_near_expiry(provided, now) {
                Ok(tok) => tok,
                Err(err) => {
                    return ApiError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "SECURITY_RNG_ERROR",
                        err,
                        false,
                    )
                    .into_response();
                }
            }
        }
        SessionTokenCheck::Grace { active_token } => Some(active_token),
    };

    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    if !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    if !headers.contains_key(header::ACCESS_CONTROL_EXPOSE_HEADERS) {
        headers.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static(ROTATED_TOKEN_WIRE_NAME),
        );
    }
    if let Some(ref rotated) = rotated_token {
        if !headers.contains_key(ROTATED_TOKEN_HEADER_NAME) {
            if let Ok(val) = HeaderValue::from_str(rotated) {
                headers.insert(ROTATED_TOKEN_HEADER_NAME, val);
            }
        }
    }
    response
}
