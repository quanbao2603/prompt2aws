//! Reusable local-first HTTP/SSE server runner (`prompt2aws-server` binary + `prompt2aws serve`).
//!
//! Zero `p2a-infrastructure` imports (`Gate 2` clean): callers compose `AppContainer` at their
//! binary entrypoint and inject [`ServerRuntimeDeps`] here.

mod background_workers;
mod preflight_bind;
mod serve;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use p2a_application::AppServices;

use crate::build_router;
use crate::cli_args::ServerArgs;

use background_workers::spawn_background_workers;
use preflight_bind::preflight_and_bind;
use serve::{serve_with_graceful_shutdown, shutdown_signal};

pub use preflight_bind::{is_strict_loopback_ip, parse_bind_socket_addr, preflight_server_startup};

/// Atomic workspace file writer callback injected from the binary composition root.
pub type WorkspaceBytesWriteFn = Arc<dyn Fn(&Path, &[u8]) -> Result<PathBuf, String> + Send + Sync>;

/// Injected runtime dependencies for starting the local Web Canvas & optional `/mcp` server.
#[derive(Clone)]
pub struct ServerRuntimeDeps {
    pub services: Arc<AppServices>,
    pub workspace_root: PathBuf,
    pub write_workspace_bytes: WorkspaceBytesWriteFn,
    pub log_stderr: fn(&str, &str, &str),
}

impl std::fmt::Debug for ServerRuntimeDeps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerRuntimeDeps")
            .field("workspace_root", &self.workspace_root)
            .finish_non_exhaustive()
    }
}

/// Final server exit status plus whether a graceful self-update restart was requested.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ServerRunOutcome {
    pub exit_code: ExitCode,
    pub restart_requested: bool,
}

/// Starts the server with default OS signal graceful shutdown (`Ctrl+C` / `SIGTERM`).
pub async fn run_server_with_services(args: ServerArgs, deps: ServerRuntimeDeps) -> ExitCode {
    run_server_with_shutdown(args, deps, shutdown_signal()).await
}

/// Starts the server returning [`ServerRunOutcome`] (preserves default OS signal shutdown).
pub async fn run_server_with_restart(
    args: ServerArgs,
    deps: ServerRuntimeDeps,
) -> ServerRunOutcome {
    run_server_with_restart_and_shutdown(args, deps, shutdown_signal()).await
}

/// Starts the server with an explicit shutdown future (reusable by tests and multicall wrappers).
pub async fn run_server_with_shutdown<F>(
    args: ServerArgs,
    deps: ServerRuntimeDeps,
    shutdown: F,
) -> ExitCode
where
    F: Future<Output = ()> + Send + 'static,
{
    run_server_with_restart_and_shutdown(args, deps, shutdown)
        .await
        .exit_code
}

/// Starts the server racing OS shutdown against an in-process self-update graceful restart signal.
pub async fn run_server_with_restart_and_shutdown<F>(
    args: ServerArgs,
    deps: ServerRuntimeDeps,
    shutdown: F,
) -> ServerRunOutcome
where
    F: Future<Output = ()> + Send + 'static,
{
    let log = deps.log_stderr;
    let mut bound_ctx = match preflight_and_bind(&args, &deps).await {
        Ok(ctx) => ctx,
        Err(err) => {
            log("ERROR", "server", &err);
            return ServerRunOutcome {
                exit_code: ExitCode::from(2),
                restart_requested: false,
            };
        }
    };
    let restart_notify = bound_ctx.state.app.restart_notify();

    let workers = match spawn_background_workers(&args, &deps, &mut bound_ctx).await {
        Ok(w) => w,
        Err(err) => {
            log("ERROR", "server", &err);
            return ServerRunOutcome {
                exit_code: ExitCode::from(2),
                restart_requested: false,
            };
        }
    };

    let state_app = bound_ctx.state.app.clone();
    let app = build_router(bound_ctx.state);
    let combined_shutdown = async move {
        tokio::select! {
            () = shutdown => {}
            () = restart_notify.notified() => {}
        }
    };
    let serve_result = serve_with_graceful_shutdown(
        bound_ctx.listener,
        app,
        bound_ctx.bound,
        &args,
        combined_shutdown,
        log,
    )
    .await;
    workers.shutdown(&deps.services, log).await;

    let restart_requested = state_app.is_restart_requested();
    if let Err(err) = serve_result {
        log(
            "ERROR",
            "server",
            &format!("server exited with error: {err}"),
        );
        return ServerRunOutcome {
            exit_code: ExitCode::from(2),
            restart_requested,
        };
    }
    ServerRunOutcome {
        exit_code: ExitCode::SUCCESS,
        restart_requested,
    }
}
