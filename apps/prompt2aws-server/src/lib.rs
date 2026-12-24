//! Local-first Axum HTTP/SSE server for `prompt2aws` Web Canvas (`AGENTS.md` §10 & §15).
//!
//! Security invariants:
//! - Default bind is strictly `127.0.0.1` (never `0.0.0.0` by default).
//! - Every `/api/v1/*` route enforces `Host` allowlist, `Origin` CSRF guard, constant-time
//!   `X-P2A-Token` verification, and a `4 MiB` body limit.
//! - Zero business rules in HTTP handlers: routes only translate versioned DTOs and invoke
//!   `p2a-application` use cases (with `spawn_blocking` for SQLite/export I/O).

pub mod cli_args;
pub mod dto;
pub mod dto_docs;
pub mod dto_workbench;
pub mod eca_routes;
pub mod middleware;
pub mod routes;
pub mod runner;
pub mod runtime_descriptor;
mod runtime_support;
pub mod state;
pub use state::token_state;
pub mod workbench;

pub use middleware::{
    constant_time_eq, generate_mcp_http_token_with, generate_session_token_with,
    generate_token_256_from_auth, host_guard, is_allowed_host, is_allowed_origin,
};
pub use routes::build_router;
pub use runner::{
    is_strict_loopback_ip, parse_bind_socket_addr, preflight_server_startup,
    run_server_with_restart, run_server_with_restart_and_shutdown, run_server_with_services,
    run_server_with_shutdown, ServerRunOutcome, ServerRuntimeDeps, WorkspaceBytesWriteFn,
};
pub use state::{
    AppFacadeState, McpBridgeState, ProposalCacheState, ServerState, SessionAuthState, SseEventHub,
};
