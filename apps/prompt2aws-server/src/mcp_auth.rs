//! Strict credential isolation and anti-CSRF guards for Streamable HTTP `POST /mcp` (`ADR-020` §1.3–1.4).
//!
//! Enforces zero cross-acceptance between `WebUser` `session_token` (`X-P2A-Token`) and
//! `McpAgent` `mcp_http_token` (`Authorization: Bearer` / `X-P2A-Mcp-Token`).

use axum::http::{header, HeaderMap, StatusCode};

use crate::dto::ApiError;
use crate::middleware::{constant_time_eq, MCP_TOKEN_HEADER_NAME, TOKEN_HEADER_NAME};
use crate::state::McpBridgeState;

/// Rejects `mcp_http_token` or Bearer credentials sent to the Web Canvas bootstrap route `/` (`ADR-020` §1.3).
pub fn reject_mcp_token_on_web_root(
    mcp_bridge: &McpBridgeState,
    headers: &HeaderMap,
) -> Result<(), ApiError> {
    if headers.contains_key(MCP_TOKEN_HEADER_NAME) || headers.contains_key(header::AUTHORIZATION) {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "SECURITY_MCP_TOKEN_FORBIDDEN_ON_WEB",
            "MCP HTTP credentials are not accepted on Web Canvas root route",
            false,
        ));
    }
    if let Some(raw_web_tok) = headers.get(TOKEN_HEADER_NAME) {
        if let Ok(tok) = raw_web_tok.to_str() {
            let now = crate::state::unix_now_secs();
            if mcp_bridge.verify_mcp_http_token(tok, now) {
                return Err(ApiError::new(
                    StatusCode::UNAUTHORIZED,
                    "SECURITY_MCP_TOKEN_FORBIDDEN_ON_WEB",
                    "MCP HTTP credentials are not accepted on Web Canvas root route",
                    false,
                ));
            }
        }
    }
    Ok(())
}

/// Validates `Origin` duplication and `Sec-Fetch-Site` anti-CSRF guards for `POST /mcp` (`ADR-020` §1.4).
pub fn validate_mcp_http_browser_guards(headers: &HeaderMap) -> Result<(), ApiError> {
    if headers.get_all(header::ORIGIN).iter().count() > 1 {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "SECURITY_ORIGIN_REJECTED",
            "Multiple Origin headers are forbidden",
            false,
        ));
    }
    for raw in headers.get_all("sec-fetch-site") {
        let Ok(val) = raw.to_str() else {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "SECURITY_CROSS_SITE_REJECTED",
                "Sec-Fetch-Site header contains non-UTF-8 bytes",
                false,
            ));
        };
        if val.trim().eq_ignore_ascii_case("cross-site") {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "SECURITY_CROSS_SITE_REJECTED",
                "Cross-site browser requests to /mcp are forbidden",
                false,
            ));
        }
    }
    Ok(())
}

/// Verifies `mcp_http_token` on `POST /mcp` via `Authorization: Bearer <token>` or `X-P2A-Mcp-Token`
/// in constant time, strictly rejecting `WebUser` `X-P2A-Token` and query-string tokens (`ADR-020` §1.3).
pub fn verify_mcp_http_auth(
    mcp_bridge: &McpBridgeState,
    uri_query: Option<&str>,
    headers: &HeaderMap,
) -> Result<(), ApiError> {
    if let Some(query) = uri_query {
        let lower_q = query.to_ascii_lowercase();
        if lower_q.contains("token=")
            || lower_q.contains("x-p2a-token=")
            || lower_q.contains("x-p2a-mcp-token=")
            || lower_q.contains("mcp_token=")
            || lower_q.contains("access_token=")
        {
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "SECURITY_TOKEN_IN_QUERY_FORBIDDEN",
                "Tokens must never be passed in URL query strings; use Authorization: Bearer or X-P2A-Mcp-Token",
                false,
            ));
        }
    }

    if headers.contains_key(TOKEN_HEADER_NAME) {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "SECURITY_WEB_TOKEN_FORBIDDEN_ON_MCP",
            "WebUser X-P2A-Token is not accepted on /mcp; use Authorization: Bearer or X-P2A-Mcp-Token",
            false,
        ));
    }

    let bearer = extract_single_bearer_token(headers)?;
    let mcp_hdr = extract_single_mcp_token_header(headers)?;
    let candidate = match (bearer, mcp_hdr) {
        (Some(a), Some(b)) => {
            if !constant_time_eq(a.as_bytes(), b.as_bytes()) {
                return Err(mcp_auth_invalid("Conflicting MCP authentication headers"));
            }
            a
        }
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => {
            return Err(mcp_auth_invalid(
                "Missing MCP HTTP token; supply Authorization: Bearer <token> or X-P2A-Mcp-Token",
            ));
        }
    };

    let now = crate::state::unix_now_secs();
    if !mcp_bridge.verify_mcp_http_token(candidate, now) {
        return Err(mcp_auth_invalid(
            "Missing, expired, or invalid MCP HTTP token",
        ));
    }
    Ok(())
}

fn mcp_auth_invalid(msg: &'static str) -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "SECURITY_MCP_TOKEN_INVALID",
        msg,
        false,
    )
}

fn extract_single_bearer_token(headers: &HeaderMap) -> Result<Option<&str>, ApiError> {
    let mut iter = headers.get_all(header::AUTHORIZATION).iter();
    let Some(raw) = iter.next() else {
        return Ok(None);
    };
    if iter.next().is_some() {
        return Err(mcp_auth_invalid(
            "Multiple Authorization headers are forbidden",
        ));
    }
    let val = raw
        .to_str()
        .map_err(|_| mcp_auth_invalid("Authorization header contains non-UTF-8 bytes"))?;
    let trimmed = val.trim();
    if trimmed.len() <= 7 || !trimmed[..7].eq_ignore_ascii_case("bearer ") {
        return Err(mcp_auth_invalid(
            "Authorization header must use Bearer scheme",
        ));
    }
    let token = trimmed[7..].trim();
    if token.is_empty() || token.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Err(mcp_auth_invalid("Malformed Bearer token"));
    }
    Ok(Some(token))
}

fn extract_single_mcp_token_header(headers: &HeaderMap) -> Result<Option<&str>, ApiError> {
    let mut iter = headers.get_all(MCP_TOKEN_HEADER_NAME).iter();
    let Some(raw) = iter.next() else {
        return Ok(None);
    };
    if iter.next().is_some() {
        return Err(mcp_auth_invalid(
            "Multiple X-P2A-Mcp-Token headers are forbidden",
        ));
    }
    let val = raw
        .to_str()
        .map_err(|_| mcp_auth_invalid("X-P2A-Mcp-Token header contains non-UTF-8 bytes"))?;
    let token = val.trim();
    if token.is_empty() || token.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Err(mcp_auth_invalid("Malformed X-P2A-Mcp-Token header"));
    }
    Ok(Some(token))
}
