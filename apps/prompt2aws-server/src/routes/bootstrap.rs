//! Bootstrap HTML shell, static asset serving, health endpoint, and CSP/security headers (`P3-4`).

use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use p2a_ports::NetworkState;

use crate::dto::{ApiError, HealthCapabilitiesDto, HealthResponseDto, API_CONTRACT_VERSION};
use crate::middleware::{ROTATED_TOKEN_HEADER_NAME, ROTATED_TOKEN_WIRE_NAME};
use crate::state::{AppFacadeState, McpBridgeState, SessionAuthState};

mod embedded_web {
    include!(concat!(env!("OUT_DIR"), "/embedded_web.rs"));
}

/// Validates and normalizes a static web asset relative path, rejecting traversal (`..`),
/// backslashes, control characters, drive prefixes, or leading slashes (`AGENTS.md` §15.5).
fn sanitize_static_asset_rel_path(raw: &str) -> Option<String> {
    if raw.is_empty()
        || raw.len() > 512
        || raw.starts_with('/')
        || raw.contains('\\')
        || raw.contains(':')
        || raw.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return None;
    }
    let mut parts = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

pub async fn static_asset_handler(
    State(app): State<AppFacadeState>,
    AxumPath(asset_path): AxumPath<String>,
) -> Response {
    let rel = format!("assets/{asset_path}");
    let Some(safe_rel) = sanitize_static_asset_rel_path(&rel) else {
        return StatusCode::FORBIDDEN.into_response();
    };

    let content_type = match asset_path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "json" | "map" => "application/json; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        _ => "application/octet-stream",
    };

    if let Some(web_dir) = app.clone_static_web_dir() {
        let safe_clone = safe_rel.clone();
        let read_res = tokio::task::spawn_blocking(move || -> Option<Vec<u8>> {
            let canon_root = std::fs::canonicalize(&web_dir).ok()?;
            let candidate = std::fs::canonicalize(canon_root.join(&safe_clone)).ok()?;
            if !candidate.starts_with(&canon_root) || !candidate.is_file() {
                return None;
            }
            std::fs::read(&candidate).ok()
        })
        .await;
        if let Ok(Some(bytes)) = read_res {
            return (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, content_type),
                    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                    (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
                ],
                bytes,
            )
                .into_response();
        }
    }

    if let Some(bytes) = embedded_web::embedded_asset(safe_rel.as_str()) {
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, content_type),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
            ],
            bytes,
        )
            .into_response();
    }

    StatusCode::NOT_FOUND.into_response()
}

fn build_bootstrap_headers(nonce: &str) -> Result<HeaderMap, ApiError> {
    let csp = format!(
        "default-src 'self'; script-src 'self' 'nonce-{nonce}'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'"
    );
    let csp_value = HeaderValue::from_str(&csp).map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "SECURITY_HEADER_ERROR",
            err.to_string(),
            false,
        )
    })?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, no-cache, must-revalidate"),
    );
    headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::CONTENT_SECURITY_POLICY, csp_value);
    Ok(headers)
}

fn inject_bootstrap_script(raw: &str, bootstrap_script: &str) -> String {
    if raw.contains("</head>") {
        raw.replacen("</head>", &format!("{bootstrap_script}</head>"), 1)
    } else {
        format!("{bootstrap_script}{raw}")
    }
}

pub async fn index_bootstrap_handler(
    State(app): State<AppFacadeState>,
    State(session_auth): State<SessionAuthState>,
    State(mcp_bridge): State<McpBridgeState>,
    req_headers: HeaderMap,
) -> Response {
    if let Err(err) =
        crate::routes::mcp_auth::reject_mcp_token_on_web_root(&mcp_bridge, &req_headers)
    {
        return err.into_response();
    }
    // Inject ephemeral per-process session token ONLY into volatile JS memory (never localStorage),
    // guarded by a fresh CSPRNG CSP nonce (`P3-4`) and strict anti-framing/anti-caching headers.
    let nonce = match session_auth.random_nonce_hex() {
        Ok(n) => n,
        Err(err) => {
            return err.into_response();
        }
    };
    let headers = match build_bootstrap_headers(&nonce) {
        Ok(h) => h,
        Err(err) => return err.into_response(),
    };
    let active_token =
        match session_auth.ensure_bootstrap_session_token(session_auth.now_epoch_secs()) {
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
        };
    let bootstrap_script = format!(
        "<script nonce=\"{nonce}\">window.__P2A_BOOTSTRAP__={{apiVersion:\"{API_CONTRACT_VERSION}\",token:\"{active_token}\"}};</script>",
    );

    if let Some(dir) = app.static_web_dir() {
        let index_path = dir.join("index.html");
        if let Ok(Ok(raw)) =
            tokio::task::spawn_blocking(move || std::fs::read_to_string(&index_path)).await
        {
            return (
                headers,
                Html(inject_bootstrap_script(&raw, &bootstrap_script)),
            )
                .into_response();
        }
    }
    if let Some(raw) = embedded_web::embedded_index_html() {
        return (
            headers,
            Html(inject_bootstrap_script(raw, &bootstrap_script)),
        )
            .into_response();
    }
    (
        headers,
        Html(format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>prompt2aws Local Canvas</title>{bootstrap_script}</head><body><div id=\"root\">prompt2aws local server running (build frontend/web to load full canvas UI).</div></body></html>"
        )),
    )
        .into_response()
}

pub const SPA_WORKBENCH_TABS: &[&str] = &[
    "canvas",
    "findings",
    "drift",
    "terraform",
    "pricing",
    "simulation",
    "discovery",
];

fn is_valid_spa_doc_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 256
        && raw != "."
        && raw != ".."
        && !raw.contains('\\')
        && !raw.bytes().any(|b| b < 0x20 || b == 0x7f)
}

pub async fn spa_doc_bootstrap_handler(
    State(app): State<AppFacadeState>,
    State(session_auth): State<SessionAuthState>,
    State(mcp_bridge): State<McpBridgeState>,
    AxumPath(doc_id): AxumPath<String>,
    req_headers: HeaderMap,
) -> Response {
    if !is_valid_spa_doc_id(&doc_id) {
        return StatusCode::NOT_FOUND.into_response();
    }
    index_bootstrap_handler(
        State(app),
        State(session_auth),
        State(mcp_bridge),
        req_headers,
    )
    .await
}

pub async fn spa_doc_tab_bootstrap_handler(
    State(app): State<AppFacadeState>,
    State(session_auth): State<SessionAuthState>,
    State(mcp_bridge): State<McpBridgeState>,
    AxumPath((doc_id, tab)): AxumPath<(String, String)>,
    req_headers: HeaderMap,
) -> Response {
    if !is_valid_spa_doc_id(&doc_id) || !SPA_WORKBENCH_TABS.contains(&tab.as_str()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    index_bootstrap_handler(
        State(app),
        State(session_auth),
        State(mcp_bridge),
        req_headers,
    )
    .await
}

const FAVICON_SVG: &str = include_str!("../../../../docs/assets/logo.svg");

pub async fn favicon_handler() -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        FAVICON_SVG,
    )
        .into_response()
}

pub async fn health_handler(State(app): State<AppFacadeState>) -> Json<HealthResponseDto> {
    let catalog = app.catalog().snapshot();
    Json(HealthResponseDto {
        api_version: API_CONTRACT_VERSION.to_string(),
        status: "ok".to_string(),
        network_state: NetworkState::LocalOnly,
        catalog_asset_mode: catalog.asset_mode().as_str().to_string(),
        catalog_total_icons: catalog.catalog().icons.len(),
        catalog_release_date: catalog.catalog().source.release_date.clone(),
        capabilities: HealthCapabilitiesDto {
            edge_description: true,
            max_edge_description_bytes: p2a_schema::MAX_EDGE_DESCRIPTION_BYTES,
        },
    })
}

/// `POST /api/v1/session/refresh` — Rotates the active session token via CSPRNG while
/// keeping `previous_token` valid for `ROTATED_TOKEN_GRACE_SECS` (`F-R17-10`).
pub async fn session_refresh_handler(State(session_auth): State<SessionAuthState>) -> Response {
    let (api_token, expires_at_unix) =
        match session_auth.rotate_session_token_csprng(session_auth.now_epoch_secs()) {
            Ok(pair) => pair,
            Err(err) => {
                return ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "SECURITY_RNG_ERROR",
                    err,
                    false,
                )
                .into_response();
            }
        };

    let mut resp = Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "api_token": api_token,
        "expires_at_unix": expires_at_unix
    }))
    .into_response();
    let headers = resp.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static(ROTATED_TOKEN_WIRE_NAME),
    );
    if let Ok(val) = HeaderValue::from_str(&api_token) {
        headers.insert(ROTATED_TOKEN_HEADER_NAME, val);
    }
    resp
}
