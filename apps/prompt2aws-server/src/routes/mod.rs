//! Thin Axum `/api/v1` HTTP routes & bootstrap HTML shell (`AGENTS.md` §3.2, §10 & §16.0).
//!
//! All business rules live in `Arc<AppServices>` (`p2a-application`); all blocking
//! SQLite/layout/export/catalog work runs via `tokio::task::spawn_blocking` (`AGENTS.md` §12).
//! ZERO `p2a-infrastructure` or concrete outbound adapter imports live here.

pub mod ai;
pub mod ai_ask;
pub mod ai_distill;
pub mod ai_long_spec;
pub mod bootstrap;
pub mod canvas_commands;
pub mod catalog;
pub mod documents;
pub mod documents_replace;
pub mod drift_sync;
pub mod export;
pub mod export_bundle;
pub mod export_bundle_zip;
#[cfg(feature = "mcp-http")]
pub mod mcp_http;
pub mod mcp_token;
pub mod pages;
pub mod versions;

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::DefaultBodyLimit;
use axum::http::StatusCode;
use axum::middleware;
use axum::routing::{delete, get, patch, post};
use axum::Router;
use p2a_ports::AtomicCancelFlag;

use crate::dto::ApiError;
use crate::eca_routes::{
    create_review_run_handler, import_iac_preview_handler, list_aws_workloads_handler,
    review_autofix_preview_handler, review_document_aws_live_handler, review_document_handler,
    validate_document_iac_handler,
};
use crate::middleware::{host_guard, security_guard};
use crate::state::{McpBridgeState, ServerState, SessionAuthState};
use crate::workbench::{
    discovery::{discovery_preview_handler, discovery_targets_handler},
    events::sse_events_handler,
    iac::workbench_terraform_handler,
    import::{import_drawio_handler, import_yaml_handler},
    mcp_approvals::{
        decide_mcp_proposal_handler, decide_workspace_mcp_proposal_handler,
        list_mcp_proposals_handler, list_workspace_mcp_proposals_handler,
        preview_mcp_proposal_handler, preview_workspace_mcp_proposal_handler,
    },
    models::{
        delete_byok_session_handler, delete_session_model_handler, get_byok_status_handler,
        list_session_models_handler, save_session_model_handler, set_byok_session_handler,
        test_byok_session_handler, test_session_model_handler,
    },
    pricing::{
        pricing_catalog_handler, pricing_sync_handler, workbench_pricing_handler,
        workbench_pricing_live_handler, workbench_pricing_what_if_handler,
    },
    samples::{create_from_sample_handler, reset_sample_handler, save_copy_handler},
    simulation::workbench_simulate_handler,
};

/// Default `/api/v1` request body limit (`4 MiB`).
const DEFAULT_API_MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// Expanded body ceiling strictly for Vision-capable AI endpoints (~4 MiB raw image => ~5.6 MB base64 + JSON).
const AI_VISION_MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// RAII request-drop cancellation guard (`P1-6`, `P2-2`): sets the pure `AtomicCancelFlag`
/// as soon as Axum drops an in-flight HTTP handler future (e.g., client disconnect).
pub(crate) struct CancelOnDrop(Arc<AtomicCancelFlag>);

impl CancelOnDrop {
    pub(crate) fn new() -> Self {
        Self(Arc::new(AtomicCancelFlag::new()))
    }

    pub(crate) fn flag(&self) -> &AtomicCancelFlag {
        self.0.as_ref()
    }

    pub(crate) fn arc(&self) -> Arc<AtomicCancelFlag> {
        Arc::clone(&self.0)
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub(crate) fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn unix_now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

pub(crate) fn server_join_error(err: tokio::task::JoinError) -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "SERVER_JOIN",
        err.to_string(),
        false,
    )
}

pub(crate) fn doc_not_found_error() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "DOC_NOT_FOUND",
        "document not found",
        false,
    )
}

fn build_document_routes() -> Router<ServerState> {
    Router::new()
        .route(
            "/documents",
            get(documents::list_documents_handler).post(documents::save_document_handler),
        )
        .route(
            "/documents/replace-preview",
            post(documents_replace::replace_preview_handler),
        )
        .route(
            "/documents/{id}/replace-commit",
            post(documents_replace::replace_commit_handler),
        )
        .route(
            "/documents/generate",
            post(ai::ai_generate_handler).layer(DefaultBodyLimit::max(AI_VISION_MAX_BODY_BYTES)),
        )
        .route("/documents/import-yaml", post(import_yaml_handler))
        .route("/documents/from-sample", post(create_from_sample_handler))
        .route(
            "/documents/{id}",
            get(documents::get_document_handler).delete(documents::delete_document_handler),
        )
        .route(
            "/documents/{id}/delete-approval",
            post(documents::request_delete_approval_handler),
        )
        .route("/documents/{id}/pages", post(pages::add_page_handler))
        .route(
            "/documents/{id}/pages/{page_id}",
            patch(pages::rename_page_handler).delete(pages::delete_page_handler),
        )
        .route("/documents/{id}/reset-sample", post(reset_sample_handler))
        .route("/documents/{id}/save-copy", post(save_copy_handler))
        .route(
            "/documents/{id}/layout",
            get(documents::layout_document_handler),
        )
        .route(
            "/documents/{id}/layout-patch",
            post(documents::apply_layout_patch_handler),
        )
        .route(
            "/documents/{id}/topology-patch",
            post(documents::apply_topology_patch_handler),
        )
        .route(
            "/documents/{id}/commands/add-element",
            post(canvas_commands::add_element_command_handler),
        )
        .route(
            "/documents/{id}/commands/auto-layout",
            post(canvas_commands::auto_layout_command_handler),
        )
        .route(
            "/documents/{id}/commands/move-node-parent",
            post(canvas_commands::move_node_parent_command_handler),
        )
        .route(
            "/documents/{id}/commands/duplicate",
            post(canvas_commands::duplicate_elements_command_handler),
        )
        .route(
            "/documents/{id}/versions",
            get(versions::list_versions_handler),
        )
        .route(
            "/documents/{id}/versions/{vid}/diff",
            get(versions::version_diff_handler),
        )
        .route(
            "/documents/{id}/versions/{vid}/restore",
            post(versions::restore_version_handler),
        )
        .route(
            "/documents/{id}/undo",
            post(versions::undo_document_handler),
        )
        .route(
            "/documents/{id}/redo",
            post(versions::redo_document_handler),
        )
        .route(
            "/documents/{id}/ai/propose",
            post(ai::ai_propose_handler).layer(DefaultBodyLimit::max(AI_VISION_MAX_BODY_BYTES)),
        )
        .route("/documents/{id}/ai/ask", post(ai_ask::ai_ask_handler))
        .route("/documents/{id}/ai/commit", post(ai::ai_commit_handler))
        .route(
            "/documents/{id}/ai/messages",
            get(ai::list_ai_messages_handler).delete(ai::clear_ai_messages_handler),
        )
        .route(
            "/documents/{id}/mcp-proposals",
            get(list_mcp_proposals_handler),
        )
        .route(
            "/documents/{id}/mcp-proposals/{pid}/preview",
            get(preview_mcp_proposal_handler),
        )
        .route(
            "/documents/{id}/mcp-proposals/{pid}/decide",
            post(decide_mcp_proposal_handler),
        )
        .route(
            "/documents/{id}/export",
            post(export::export_document_handler),
        )
        .route(
            "/documents/{id}/export-bundle",
            post(export_bundle::export_bundle_handler),
        )
        .route(
            "/documents/{id}/workbench/terraform",
            get(workbench_terraform_handler),
        )
        .route(
            "/documents/{id}/workbench/pricing",
            get(workbench_pricing_handler).post(workbench_pricing_what_if_handler),
        )
        .route(
            "/documents/{id}/workbench/pricing/live",
            post(workbench_pricing_live_handler),
        )
        .route("/pricing/sync", post(pricing_sync_handler))
        .route("/pricing/catalog", get(pricing_catalog_handler))
        .route(
            "/documents/{id}/workbench/simulate",
            post(workbench_simulate_handler),
        )
        .route("/documents/{id}/review", get(review_document_handler))
        .route(
            "/documents/{id}/review/aws-live",
            post(review_document_aws_live_handler),
        )
        .route(
            "/documents/{id}/review/runs",
            post(create_review_run_handler),
        )
        .route(
            "/documents/{id}/review/autofix-preview",
            post(review_autofix_preview_handler),
        )
        .route(
            "/documents/{id}/iac/validate",
            post(validate_document_iac_handler),
        )
        .route(
            "/documents/{id}/iac/bundle.zip",
            get(crate::workbench::iac_bundle::workbench_iac_bundle_zip_handler),
        )
        .route(
            "/documents/{id}/drift/compare-path",
            post(drift_sync::drift_compare_path_handler),
        )
        .route(
            "/documents/{id}/drift/sync-apply",
            post(drift_sync::drift_sync_apply_handler),
        )
}

fn build_api_routes(session_auth: SessionAuthState) -> Router<ServerState> {
    build_document_routes()
        .route("/health", get(bootstrap::health_handler))
        .route("/session/refresh", post(bootstrap::session_refresh_handler))
        .route("/events", get(sse_events_handler))
        .route(
            "/ai/distill-spec",
            post(ai_distill::ai_distill_spec_handler),
        )
        .route(
            "/session/byok",
            get(get_byok_status_handler).post(set_byok_session_handler),
        )
        .route(
            "/session/byok/{provider}",
            delete(delete_byok_session_handler),
        )
        .route("/session/byok/test", post(test_byok_session_handler))
        .route(
            "/session/models",
            get(list_session_models_handler).post(save_session_model_handler),
        )
        .route("/session/models/test", post(test_session_model_handler))
        .route("/session/models/{id}", delete(delete_session_model_handler))
        .route("/discovery/targets", get(discovery_targets_handler))
        .route("/discovery/preview", post(discovery_preview_handler))
        .route("/governance/aws-workloads", get(list_aws_workloads_handler))
        .route("/mcp-proposals", get(list_workspace_mcp_proposals_handler))
        .route("/mcp/token", get(mcp_token::get_mcp_token_handler))
        .route(
            "/mcp/token/rotate",
            post(mcp_token::rotate_mcp_token_handler),
        )
        .route(
            "/mcp-proposals/{pid}/preview",
            get(preview_workspace_mcp_proposal_handler),
        )
        .route(
            "/mcp-proposals/{pid}/decide",
            post(decide_workspace_mcp_proposal_handler),
        )
        .route(
            "/workspace/iac-files",
            get(drift_sync::list_workspace_iac_files_handler),
        )
        .route("/import/drawio", post(import_drawio_handler))
        .route("/import/iac-preview", post(import_iac_preview_handler))
        .route("/catalog/search", get(catalog::catalog_search_handler))
        .route("/catalog/metadata", get(catalog::catalog_metadata_handler))
        .route("/catalog/sync", post(catalog::catalog_sync_handler))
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
