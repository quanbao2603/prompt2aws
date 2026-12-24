//! Workbench `/api/v1` endpoints: built-in AWS samples, YAML/Draw.io import, Terraform/Pricing,
//! pure simulation, read-only cloud discovery, RAM-only BYOK/custom models, MCP proposal review,
//! and bounded SSE events (`AGENTS.md` §3.2 & §16.0).
//!
//! All handlers are thin HTTP adapters delegating strictly to `Arc<AppServices>` (zero
//! `p2a-infrastructure` imports, zero duplicate sample templates, zero direct domain bypasses).

mod aws_sso;
mod discovery;
mod events;
pub(crate) mod iac;
mod import;
mod mcp_approvals;
mod ministack_sandbox;
mod models;
mod pricing;
mod samples;
mod simulation;
pub mod wal_watcher;

use axum::routing::{delete, get, post};
use axum::Router;

use crate::state::ServerState;
pub(crate) use discovery::resolve_discovery_target;

pub(crate) fn api_routes() -> Router<ServerState> {
    Router::new()
        .route("/events", get(events::sse_events_handler))
        .route(
            "/session/byok",
            get(models::get_byok_status_handler).post(models::set_byok_session_handler),
        )
        .route(
            "/session/byok/{provider}",
            delete(models::delete_byok_session_handler),
        )
        .route(
            "/session/byok/test",
            post(models::test_byok_session_handler),
        )
        .route(
            "/session/models",
            get(models::list_session_models_handler).post(models::save_session_model_handler),
        )
        .route(
            "/session/models/test",
            post(models::test_session_model_handler),
        )
        .route(
            "/session/models/{id}",
            delete(models::delete_session_model_handler),
        )
        .route(
            "/discovery/targets",
            get(discovery::discovery_targets_handler),
        )
        .route(
            "/discovery/preview",
            post(discovery::discovery_preview_handler),
        )
        .route(
            "/discovery/test-ministack",
            post(discovery::test_ministack_handler),
        )
        .route("/aws/sso/start", post(aws_sso::aws_sso_start_handler))
        .route("/aws/sso/poll", post(aws_sso::aws_sso_poll_handler))
        .route("/aws/sso/roles", post(aws_sso::aws_sso_roles_handler))
        .route(
            "/aws/sso/credentials",
            post(aws_sso::aws_sso_credentials_handler),
        )
        .route("/aws/sso/clear", post(aws_sso::aws_sso_clear_handler))
        .route(
            "/mcp-proposals",
            get(mcp_approvals::list_workspace_mcp_proposals_handler),
        )
        .route(
            "/mcp-proposals/{pid}/preview",
            get(mcp_approvals::preview_workspace_mcp_proposal_handler),
        )
        .route(
            "/mcp-proposals/{pid}/decide",
            post(mcp_approvals::decide_workspace_mcp_proposal_handler),
        )
        .route("/import/drawio", post(import::import_drawio_handler))
        .route("/import/mermaid", post(import::import_mermaid_handler))
        .route(
            "/ministack/console",
            post(ministack_sandbox::ministack_console_handler),
        )
}

pub(crate) fn document_routes() -> Router<ServerState> {
    Router::new()
        .merge(iac::router())
        .route("/documents/import-yaml", post(import::import_yaml_handler))
        .route("/samples", get(samples::list_samples_handler))
        .route(
            "/documents/from-sample",
            post(samples::create_from_sample_handler),
        )
        .route(
            "/documents/{id}/reset-sample",
            post(samples::reset_sample_handler),
        )
        .route(
            "/documents/{id}/save-copy",
            post(samples::save_copy_handler),
        )
        .route(
            "/documents/{id}/mcp-proposals",
            get(mcp_approvals::list_mcp_proposals_handler),
        )
        .route(
            "/documents/{id}/mcp-proposals/{pid}/preview",
            get(mcp_approvals::preview_mcp_proposal_handler),
        )
        .route(
            "/documents/{id}/mcp-proposals/{pid}/decide",
            post(mcp_approvals::decide_mcp_proposal_handler),
        )
        .route(
            "/documents/{id}/workbench/pricing",
            get(pricing::workbench_pricing_handler)
                .post(pricing::workbench_pricing_what_if_handler),
        )
        .route(
            "/documents/{id}/workbench/pricing/live",
            post(pricing::workbench_pricing_live_handler),
        )
        .route("/pricing/sync", post(pricing::pricing_sync_handler))
        .route("/pricing/catalog", get(pricing::pricing_catalog_handler))
        .route(
            "/documents/{id}/workbench/simulate",
            post(simulation::workbench_simulate_handler),
        )
        .route(
            "/documents/{id}/ministack/plan",
            post(ministack_sandbox::ministack_plan_handler),
        )
        .route(
            "/documents/{id}/ministack/deploy",
            post(ministack_sandbox::ministack_deploy_handler),
        )
        .route(
            "/documents/{id}/ministack/teardown",
            post(ministack_sandbox::ministack_teardown_handler),
        )
        .route(
            "/documents/{id}/ministack/simulate-hybrid",
            post(ministack_sandbox::ministack_simulate_hybrid_handler),
        )
}
