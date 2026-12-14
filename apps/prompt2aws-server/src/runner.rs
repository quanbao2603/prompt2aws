//! Reusable local-first HTTP/SSE server runner (`prompt2aws-server` binary + `prompt2aws serve`).
//!
//! Zero `p2a-infrastructure` imports (`Gate 2` clean): callers compose `AppContainer` at their
//! binary entrypoint and inject [`ServerRuntimeDeps`] here.

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use p2a_application::{AppServices, LoopbackRuntimeDescriptor};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;

#[cfg(feature = "mcp-http")]
use crate::cli_args::build_mcp_http_config;
use crate::cli_args::{
    describe_addr_in_use, format_web_canvas_url, resolve_effective_web_dir, validate_server_args,
    ServerArgs,
};
use crate::runtime_descriptor::{
    build_runtime_descriptor, generate_instance_id, persist_runtime_descriptor_with,
    remove_runtime_descriptor_if_owner,
};
use crate::state::unix_now_secs;
#[cfg(feature = "mcp-http")]
use crate::state::McpTokenSource;
#[cfg(feature = "mcp-http")]
use crate::token_state::{load_mcp_http_token_from_env, load_mcp_http_token_from_file};
use crate::{build_router, generate_session_token, ServerState};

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

/// Parses `<host>:<port>` (handling bracketed IPv6 literals) into a [`SocketAddr`].
pub fn parse_bind_socket_addr(host: &str, port: u16) -> Result<SocketAddr, String> {
    let trimmed = host.trim();
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    let ip: IpAddr = unbracketed
        .parse()
        .map_err(|err| format!("invalid bind address '{host}:{port}': {err}"))?;
    Ok(SocketAddr::new(ip, port))
}

/// Returns `true` iff `ip` is `127.0.0.1` or `::1`.
pub fn is_strict_loopback_ip(ip: IpAddr) -> bool {
    ip == IpAddr::V4(Ipv4Addr::LOCALHOST) || ip == IpAddr::V6(Ipv6Addr::LOCALHOST)
}

/// Validates feature availability, CLI invariants, and loopback MCP requirements before container build.
pub fn preflight_server_startup(
    args: &ServerArgs,
    log_stderr: fn(&str, &str, &str),
) -> Result<SocketAddr, String> {
    #[cfg(not(feature = "mcp-http"))]
    if args.enable_mcp_http {
        return Err(
            "--enable-mcp-http requires prompt2aws-server to be compiled with Cargo feature 'mcp-http'"
                .to_string(),
        );
    }
    if args.enable_mcp_apps && !args.enable_mcp_http {
        log_stderr(
            "WARN",
            "server",
            "--enable-mcp-apps has no effect unless --enable-mcp-http is enabled",
        );
    }
    validate_server_args(args)?;
    let addr = parse_bind_socket_addr(&args.host, args.port)?;
    if args.enable_mcp_http && !is_strict_loopback_ip(addr.ip()) {
        return Err(
            "--enable-mcp-http strictly requires a loopback bind host (127.0.0.1 or ::1)"
                .to_string(),
        );
    }
    Ok(addr)
}

/// Starts the server with default OS signal graceful shutdown (`Ctrl+C` / `SIGTERM`).
pub async fn run_server_with_services(args: ServerArgs, deps: ServerRuntimeDeps) -> ExitCode {
    run_server_with_shutdown(args, deps, shutdown_signal()).await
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
    let log = deps.log_stderr;
    let addr = match preflight_server_startup(&args, log) {
        Ok(a) => a,
        Err(err) => {
            log("ERROR", "server", &err);
            return ExitCode::from(2);
        }
    };

    let token = match generate_session_token() {
        Ok(t) => t,
        Err(err) => {
            log("ERROR", "server", &err);
            return ExitCode::from(2);
        }
    };
    let effective_web_dir = resolve_effective_web_dir(args.web_dir.clone());
    let state = ServerState::new(Arc::clone(&deps.services), token, effective_web_dir);
    state.set_workspace_root(deps.workspace_root.clone());
    if let Err(err) = state.resolve_policy_budget_usd() {
        log(
            "WARN",
            "server",
            &format!(
                "workspace policy is in fail-closed state: {}",
                err.envelope.message
            ),
        );
    }

    #[cfg(feature = "mcp-http")]
    let mcp_bridge = if args.enable_mcp_http {
        match init_mcp_http_bridge(&deps, &state, &args) {
            Ok(b) => Some(b),
            Err(err) => {
                log("ERROR", "server", &err);
                return ExitCode::from(2);
            }
        }
    } else {
        None
    };

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let wal_handle =
        crate::workbench::wal_watcher::spawn_wal_watcher(Arc::clone(&state), shutdown_rx);
    let app = build_router(Arc::clone(&state));

    let listener = match bind_with_auto_port(addr, &args, &deps).await {
        Ok(l) => l,
        Err(err) => {
            log("ERROR", "server", &err);
            graceful_cleanup(
                &shutdown_tx,
                wal_handle,
                #[cfg(feature = "mcp-http")]
                mcp_bridge,
                &deps.workspace_root,
                None,
                log,
            )
            .await;
            return ExitCode::from(2);
        }
    };
    let bound = listener.local_addr().unwrap_or(addr);
    state.set_bound_port(bound.port());

    let persisted_descriptor = if is_strict_loopback_ip(bound.ip()) {
        let desc_res = generate_instance_id(std::process::id()).and_then(|instance_id| {
            let desc = build_runtime_descriptor(
                &deps.workspace_root,
                bound,
                args.enable_mcp_http,
                &instance_id,
                unix_now_secs(),
            )?;
            persist_runtime_descriptor_with(&desc, |rel, bytes| {
                (deps.write_workspace_bytes)(rel, bytes)
            })?;
            Ok(desc)
        });
        match desc_res {
            Ok(desc) => {
                #[cfg(feature = "mcp-http")]
                if let Some(ref bridge) = mcp_bridge {
                    bridge.set_runtime_descriptor(desc.clone());
                }
                Some(desc)
            }
            Err(err) => {
                log(
                    "ERROR",
                    "server",
                    &format!("failed persisting loopback runtime descriptor: {err}"),
                );
                graceful_cleanup(
                    &shutdown_tx,
                    wal_handle,
                    #[cfg(feature = "mcp-http")]
                    mcp_bridge,
                    &deps.workspace_root,
                    None,
                    log,
                )
                .await;
                return ExitCode::from(2);
            }
        }
    } else {
        log(
            "WARN",
            "server",
            "skipping .prompt2aws/server-runtime.json because bind address is not loopback",
        );
        None
    };

    log_startup_banners(bound, &args, log);
    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await;
    graceful_cleanup(
        &shutdown_tx,
        wal_handle,
        #[cfg(feature = "mcp-http")]
        mcp_bridge,
        &deps.workspace_root,
        persisted_descriptor.as_ref(),
        log,
    )
    .await;

    if let Err(err) = serve_result {
        log(
            "ERROR",
            "server",
            &format!("server exited with error: {err}"),
        );
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
}

async fn bind_with_auto_port(
    addr: SocketAddr,
    args: &ServerArgs,
    deps: &ServerRuntimeDeps,
) -> Result<TcpListener, String> {
    match TcpListener::bind(addr).await {
        Ok(l) => Ok(l),
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
            let hint = describe_addr_in_use(&deps.workspace_root, addr);
            if args.auto_port && addr.port() != 0 {
                (deps.log_stderr)(
                    "WARN",
                    "server",
                    &format!("{hint}; --auto-port falling back to ephemeral port :0"),
                );
                let fallback = SocketAddr::new(addr.ip(), 0);
                TcpListener::bind(fallback)
                    .await
                    .map_err(|e2| format!("failed binding ephemeral fallback {fallback}: {e2}"))
            } else {
                Err(hint)
            }
        }
        Err(err) => Err(format!("failed binding {addr}: {err}")),
    }
}

fn log_startup_banners(bound: SocketAddr, args: &ServerArgs, log: fn(&str, &str, &str)) {
    let canvas_url = format_web_canvas_url(bound, args.doc.as_deref());
    log(
        "INFO",
        "server",
        &format!("prompt2aws-server listening on {canvas_url} (local-only)"),
    );
    if args.print_url {
        log("INFO", "server", &format!("Web Canvas URL: {canvas_url}"));
    }
    if args.enable_mcp_http {
        log(
            "INFO",
            "server",
            &format!(
                "MCP Streamable HTTP endpoint enabled at http://{bound}/mcp (protocol 2026-07-28; mcp_apps_enabled={}; mcp_http_legacy_enabled={}; auth: Authorization: Bearer <mcp_http_token> or X-P2A-Mcp-Token; isolated 256-bit mcp_http_token is held in memory only and omitted from .prompt2aws/server-runtime.json, Web HTML bootstrap, and telemetry logs)",
                args.enable_mcp_apps,
                args.enable_mcp_http_legacy
            ),
        );
    }
}

#[cfg(feature = "mcp-http")]
fn resolve_mcp_http_token(
    token_env: Option<&str>,
    token_file: Option<&Path>,
) -> Result<(String, McpTokenSource), String> {
    if let Some(env_name) = token_env {
        let tok = load_mcp_http_token_from_env(env_name)?;
        return Ok((tok, McpTokenSource::Env));
    }
    if let Some(path) = token_file {
        let tok = load_mcp_http_token_from_file(path)?;
        return Ok((tok, McpTokenSource::File));
    }
    let tok = crate::generate_mcp_http_token()?;
    Ok((tok, McpTokenSource::Generated))
}

#[cfg(feature = "mcp-http")]
fn init_mcp_http_bridge(
    deps: &ServerRuntimeDeps,
    state: &Arc<ServerState>,
    args: &ServerArgs,
) -> Result<Arc<prompt2aws_mcp::McpHttpBridge>, String> {
    let (mcp_http_token, source) = resolve_mcp_http_token(
        args.mcp_http_token_env.as_deref(),
        args.mcp_http_token_file.as_deref(),
    )?;
    let writer = Arc::clone(&deps.write_workspace_bytes);
    let export_writer: prompt2aws_mcp::ExportWriteFn =
        Arc::new(move |rel, bytes| writer(rel, bytes));
    let cfg = build_mcp_http_config(args, &deps.workspace_root)?;
    let bridge = Arc::new(
        prompt2aws_mcp::McpHttpBridge::new(Arc::clone(&deps.services), export_writer, cfg)
            .map_err(|err| format!("failed initializing MCP HTTP bridge: {err}"))?,
    );
    state.enable_mcp_http_with_source(
        Arc::clone(&bridge),
        mcp_http_token,
        source,
        args.enable_mcp_apps,
    );
    Ok(bridge)
}

async fn graceful_cleanup(
    shutdown_tx: &watch::Sender<bool>,
    wal_handle: JoinHandle<()>,
    #[cfg(feature = "mcp-http")] mcp_bridge: Option<Arc<prompt2aws_mcp::McpHttpBridge>>,
    workspace_root: &Path,
    descriptor: Option<&LoopbackRuntimeDescriptor>,
    log: fn(&str, &str, &str),
) {
    let _ = shutdown_tx.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(2), wal_handle).await;
    #[cfg(feature = "mcp-http")]
    if let Some(bridge) = mcp_bridge {
        bridge.shutdown_and_await().await;
    }
    if let Some(desc) = descriptor {
        if let Err(err) = remove_runtime_descriptor_if_owner(workspace_root, desc) {
            log(
                "WARN",
                "server",
                &format!("failed cleaning up runtime descriptor on shutdown: {err}"),
            );
        }
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sigterm) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sigterm.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}
