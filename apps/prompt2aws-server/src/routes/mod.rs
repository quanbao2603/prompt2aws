//! Thin Axum `/api/v1` HTTP routes & bootstrap HTML shell (`AGENTS.md` §3.2, §10 & §16.0).
//!
//! All business rules live in `Arc<AppServices>` (`p2a-application`); all blocking
//! SQLite/layout/export/catalog work runs via `tokio::task::spawn_blocking` (`AGENTS.md` §12).
//! ZERO `p2a-infrastructure` or concrete outbound adapter imports live here.

mod ai;
mod bootstrap;
mod catalog;
mod docs;
mod drift_sync;
mod export;
mod mcp_auth;
#[cfg(feature = "mcp-http")]
mod mcp_http;
mod mcp_token;
mod system_update;

use axum::extract::DefaultBodyLimit;
use axum::http::StatusCode;
use axum::middleware;
use axum::routing::{get, post};
use axum::Router;

use crate::middleware::{host_guard, security_guard};
use crate::runtime_support::DEFAULT_API_MAX_BODY_BYTES;
use crate::state::{McpBridgeState, ServerState, SessionAuthState};

fn build_api_routes(session_auth: SessionAuthState) -> Router<ServerState> {
    Router::new()
        .merge(docs::router())
        .merge(ai::router())
        .merge(export::router())
        .merge(crate::workbench::document_routes())
        .merge(crate::workbench::api_routes())
        .merge(crate::eca_routes::api_routes())
        .route("/health", get(bootstrap::health_handler))
        .route("/session/refresh", post(bootstrap::session_refresh_handler))
        .route("/mcp/token", get(mcp_token::get_mcp_token_handler))
        .route(
            "/mcp/token/rotate",
            post(mcp_token::rotate_mcp_token_handler),
        )
        .route(
            "/workspace/iac-files",
            get(drift_sync::list_workspace_iac_files_handler),
        )
        .route(
            "/workspace/iac-files/content",
            get(drift_sync::read_workspace_iac_file_handler),
        )
        .route(
            "/documents/{id}/drift/compare-path",
            post(drift_sync::drift_compare_path_handler),
        )
        .route(
            "/documents/{id}/drift/compare-cloud",
            post(drift_sync::drift_compare_cloud_handler),
        )
        .route(
            "/documents/{id}/drift/sync-apply",
            post(drift_sync::drift_sync_apply_handler),
        )
        .route("/catalog/search", get(catalog::catalog_search_handler))
        .route("/catalog/metadata", get(catalog::catalog_metadata_handler))
        .route("/catalog/sync", post(catalog::catalog_sync_handler))
        .route(
            "/system/update/check",
            get(system_update::check_update_handler),
        )
        .route(
            "/system/update/apply",
            post(system_update::apply_update_handler),
        )
        .route(
            "/system/update/rollback",
            post(system_update::rollback_update_handler),
        )
        .route(
            "/catalog/icons/{*asset_path}",
            get(catalog::catalog_icon_handler),
        )
        .merge(crate::eca_routes::waiver_routes())
        .merge(crate::eca_routes::drift_routes())
        .layer(middleware::from_fn_with_state(session_auth, security_guard))
        .layer(DefaultBodyLimit::max(DEFAULT_API_MAX_BODY_BYTES))
}

#[cfg(feature = "mcp-http")]
fn attach_mcp_http_route(
    router: Router<ServerState>,
    mcp_bridge: &McpBridgeState,
) -> Router<ServerState> {
    if mcp_bridge.is_mcp_http_enabled() {
        let legacy_enabled = mcp_bridge
            .mcp_bridge()
            .is_some_and(|b| b.is_legacy_enabled());
        let method_router = if legacy_enabled {
            post(mcp_http::mcp_http_post_handler)
                .get(mcp_http::mcp_http_get_handler)
                .delete(mcp_http::mcp_http_delete_handler)
        } else {
            post(mcp_http::mcp_http_post_handler)
        };
        router.route(
            "/mcp",
            method_router.layer(DefaultBodyLimit::max(
                prompt2aws_mcp::MAX_MCP_HTTP_BODY_BYTES,
            )),
        )
    } else {
        router
    }
}

#[cfg(not(feature = "mcp-http"))]
fn attach_mcp_http_route(
    router: Router<ServerState>,
    _mcp_bridge: &McpBridgeState,
) -> Router<ServerState> {
    router
}

pub fn build_router(state: impl Into<ServerState>) -> Router {
    let state: ServerState = state.into();
    let api_routes = build_api_routes(state.session_auth.clone());
    let router = Router::new()
        .route("/", get(bootstrap::index_bootstrap_handler))
        .route("/home", get(bootstrap::index_bootstrap_handler))
        .route("/findings", get(bootstrap::index_bootstrap_handler))
        .route("/drift", get(bootstrap::index_bootstrap_handler))
        .route("/terraform", get(bootstrap::index_bootstrap_handler))
        .route("/pricing", get(bootstrap::index_bootstrap_handler))
        .route("/simulation", get(bootstrap::index_bootstrap_handler))
        .route("/discovery", get(bootstrap::index_bootstrap_handler))
        .route("/docs/{id}", get(bootstrap::spa_doc_bootstrap_handler))
        .route(
            "/docs/{id}/{tab}",
            get(bootstrap::spa_doc_tab_bootstrap_handler),
        )
        .route("/favicon.ico", get(bootstrap::favicon_handler))
        .route(
            "/assets/{*asset_path}",
            get(bootstrap::static_asset_handler),
        )
        .nest("/api/v1", api_routes);

    attach_mcp_http_route(router, &state.mcp_bridge)
        .fallback(|| async { StatusCode::NOT_FOUND })
        .layer(middleware::from_fn(host_guard))
        .with_state(state)
}
