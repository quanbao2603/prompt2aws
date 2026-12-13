//! Optional `POST /mcp` Streamable HTTP `2026-07-28` route (`M3-3`, `ADR-020`).
//!
//! Thin Axum transport shell delegating JSON-RPC framing, tool/policy enforcement,
//! pagination, redaction, and `subscriptions/listen` to `prompt2aws_mcp::McpHttpBridge`.
//! Zero business rules, zero `p2a-infrastructure` imports, and zero `X-P2A-Session-Rotated`.

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_core::Stream;
use prompt2aws_mcp::{McpHttpRequest, McpHttpResponse, McpHttpSseItem, MAX_MCP_HTTP_BODY_BYTES};
use serde_json::json;

use crate::dto::ApiError;
use crate::mcp_auth::{validate_mcp_http_browser_guards, verify_mcp_http_auth};
use crate::routes::CancelOnDrop;
use crate::state::ServerState;

const MAX_MCP_HTTP_HEADER_COUNT: usize = 64;
const MAX_MCP_HTTP_HEADER_BYTES: usize = 8192;
const DEFAULT_MCP_HTTP_CLIENT_LABEL: &str = "http-mcp";

struct McpSseStream {
    rx: tokio::sync::mpsc::Receiver<McpHttpSseItem>,
    _cancel: CancelOnDrop,
}

impl Stream for McpSseStream {
    type Item = Result<Event, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(item)) => {
                Poll::Ready(Some(Ok(Event::default().event(item.event).data(item.data))))
            }
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// `POST /mcp` — Stateless `2026-07-28` MCP Streamable HTTP endpoint (JSON, 202, or request-scoped SSE).
pub async fn mcp_http_post_handler(
    State(state): State<Arc<ServerState>>,
    req: Request,
) -> Response {
    let Some(bridge) = state.mcp_bridge() else {
        return StatusCode::NOT_FOUND.into_response();
    };

    if let Err(err) = validate_mcp_http_browser_guards(req.headers()) {
        return with_mcp_security_headers(err.into_response());
    }
    if let Err(err) = verify_mcp_http_auth(&state, req.uri().query(), req.headers()) {
        return with_mcp_security_headers(err.into_response());
    }
    if let Err(err) = validate_header_bounds(req.headers()) {
        return with_mcp_security_headers(err.into_response());
    }

    let mcp_req_meta = match extract_mcp_headers(req.headers()) {
        Ok(meta) => meta,
        Err(err) => return with_mcp_security_headers(err.into_response()),
    };

    if let Err(err) = check_declared_content_length(req.headers()) {
        return with_mcp_security_headers(err.into_response());
    }

    let body_bytes = match axum::body::to_bytes(req.into_body(), MAX_MCP_HTTP_BODY_BYTES).await {
        Ok(bytes) => bytes.to_vec(),
        Err(err) => {
            let err_str = err.to_string().to_ascii_lowercase();
            let api_err = if err_str.contains("length limit") {
                ApiError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "BODY_TOO_LARGE",
                    format!("HTTP /mcp request body exceeds {MAX_MCP_HTTP_BODY_BYTES} byte limit"),
                    false,
                )
            } else {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "INVALID_BODY",
                    "failed reading HTTP /mcp request body",
                    false,
                )
            };
            return with_mcp_security_headers(api_err.into_response());
        }
    };

    let cancel = CancelOnDrop::new();
    let mcp_req = McpHttpRequest {
        body: body_bytes,
        content_type: mcp_req_meta.content_type,
        accept: mcp_req_meta.accept,
        mcp_protocol_version: mcp_req_meta.mcp_protocol_version,
        mcp_method: mcp_req_meta.mcp_method,
        mcp_name: mcp_req_meta.mcp_name,
        client_label: Some(
            mcp_req_meta
                .client_label
                .unwrap_or_else(|| DEFAULT_MCP_HTTP_CLIENT_LABEL.to_string()),
        ),
    };

    match bridge.handle_post(mcp_req, cancel.arc()).await {
        Ok(McpHttpResponse::AcceptedNotification) => {
            with_mcp_security_headers(StatusCode::ACCEPTED.into_response())
        }
        Ok(McpHttpResponse::Json(val)) => {
            with_mcp_security_headers((StatusCode::OK, Json(val)).into_response())
        }
        Ok(McpHttpResponse::SseStream(rx)) => {
            let stream = McpSseStream {
                rx,
                _cancel: cancel,
            };
            let resp = Sse::new(stream)
                .keep_alive(KeepAlive::new().interval(Duration::from_secs(20)))
                .into_response();
            with_mcp_security_headers(resp)
        }
        Err(rej) => {
            let status = StatusCode::from_u16(rej.status_code).unwrap_or(StatusCode::BAD_REQUEST);
            let resp = (
                status,
                Json(json!({
                    "error": {
                        "code": rej.code,
                        "message": rej.message
                    }
                })),
            )
                .into_response();
            with_mcp_security_headers(resp)
        }
    }
}

struct ExtractedMcpHeaders {
    content_type: Option<String>,
    accept: Option<String>,
    mcp_protocol_version: Option<String>,
    mcp_method: Option<String>,
    mcp_name: Option<String>,
    client_label: Option<String>,
}

fn validate_header_bounds(headers: &HeaderMap) -> Result<(), ApiError> {
    if headers.len() > MAX_MCP_HTTP_HEADER_COUNT {
        return Err(ApiError::new(
            StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
            "HEADER_COUNT_EXCEEDED",
            "HTTP /mcp request header count exceeds bounded limit",
            false,
        ));
    }
    for (name, value) in headers.iter() {
        if name.as_str().len() + value.as_bytes().len() > MAX_MCP_HTTP_HEADER_BYTES {
            return Err(ApiError::new(
                StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                "HEADER_TOO_LARGE",
                "HTTP /mcp request header exceeds bounded byte limit",
                false,
            ));
        }
    }
    Ok(())
}

fn extract_mcp_headers(headers: &HeaderMap) -> Result<ExtractedMcpHeaders, ApiError> {
    Ok(ExtractedMcpHeaders {
        content_type: single_utf8_header(headers, &header::CONTENT_TYPE)?,
        accept: joined_utf8_header(headers, &header::ACCEPT)?,
        mcp_protocol_version: single_utf8_header(
            headers,
            &HeaderName::from_static("mcp-protocol-version"),
        )?,
        mcp_method: single_utf8_header(headers, &HeaderName::from_static("mcp-method"))?,
        mcp_name: single_utf8_header(headers, &HeaderName::from_static("mcp-name"))?,
        client_label: single_utf8_header(headers, &HeaderName::from_static("x-p2a-mcp-client"))?,
    })
}

fn single_utf8_header(headers: &HeaderMap, name: &HeaderName) -> Result<Option<String>, ApiError> {
    let mut iter = headers.get_all(name).iter();
    let Some(first) = iter.next() else {
        return Ok(None);
    };
    if iter.next().is_some() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "DUPLICATE_HEADER",
            format!("multiple '{name}' headers are forbidden"),
            false,
        ));
    }
    let val = first.to_str().map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_HEADER_ENCODING",
            format!("header '{name}' contains non-UTF-8 bytes"),
            false,
        )
    })?;
    Ok(Some(val.to_string()))
}

fn joined_utf8_header(headers: &HeaderMap, name: &HeaderName) -> Result<Option<String>, ApiError> {
    let mut parts = Vec::new();
    for raw in headers.get_all(name) {
        let val = raw.to_str().map_err(|_| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_HEADER_ENCODING",
                format!("header '{name}' contains non-UTF-8 bytes"),
                false,
            )
        })?;
        parts.push(val);
    }
    if parts.is_empty() {
        Ok(None)
    } else {
        Ok(Some(parts.join(", ")))
    }
}

fn check_declared_content_length(headers: &HeaderMap) -> Result<(), ApiError> {
    let Some(raw) = single_utf8_header(headers, &header::CONTENT_LENGTH)? else {
        return Ok(());
    };
    let declared = raw.trim().parse::<usize>().map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_CONTENT_LENGTH",
            "invalid Content-Length header",
            false,
        )
    })?;
    if declared > MAX_MCP_HTTP_BODY_BYTES {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "BODY_TOO_LARGE",
            format!("HTTP /mcp request body exceeds {MAX_MCP_HTTP_BODY_BYTES} byte limit"),
            false,
        ));
    }
    Ok(())
}

fn with_mcp_security_headers(mut resp: Response) -> Response {
    let headers = resp.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    resp
}
