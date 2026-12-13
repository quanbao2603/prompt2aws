//! Binary entrypoint for `prompt2aws-server` (binds strictly to `127.0.0.1` by default).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use p2a_application::LoopbackRuntimeDescriptor;
use p2a_infrastructure::{
    log_redacted_stderr, AppContainer, AppContainerConfig, P2aConfig, DEFAULT_BIND_HOST,
    DEFAULT_SERVER_PORT,
};
use prompt2aws_server::runtime_descriptor::{
    build_runtime_descriptor, generate_instance_id, persist_runtime_descriptor_with,
    remove_runtime_descriptor_if_owner,
};
use prompt2aws_server::state::unix_now_secs;
use prompt2aws_server::{build_router, generate_session_token, ServerState};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;

#[derive(Debug, Parser)]
#[command(
    name = "prompt2aws-server",
    version,
    about = "Local-first HTTP/SSE server for prompt2aws Web Canvas (127.0.0.1 default)"
)]
struct ServerArgs {
    /// Bind host (default 127.0.0.1; never exposes LAN by default).
    #[arg(long, default_value = DEFAULT_BIND_HOST)]
    host: String,
    /// Bind port (0 selects an ephemeral loopback port).
    #[arg(long, default_value_t = DEFAULT_SERVER_PORT)]
    port: u16,
    /// Workspace directory allowlist.
    #[arg(long)]
    workspace: Option<PathBuf>,
    /// SQLite database path.
    #[arg(long)]
    db: Option<PathBuf>,
    /// Optional synced AWS icon catalog directory.
    #[arg(long)]
    catalog: Option<PathBuf>,
    /// Optional built frontend/web static assets directory.
    #[arg(long)]
    web_dir: Option<PathBuf>,
    /// Enable optional loopback Streamable HTTP POST /mcp endpoint (requires feature `mcp-http`).
    #[arg(long, default_value_t = false)]
    enable_mcp_http: bool,
    /// Enable opt-in MCP Apps UI resources (`io.modelcontextprotocol/ui`) when `--enable-mcp-http` is active.
    #[arg(long, default_value_t = false)]
    enable_mcp_apps: bool,
}

fn parse_bind_socket_addr(host: &str, port: u16) -> Result<SocketAddr, String> {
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

fn is_strict_loopback_ip(ip: IpAddr) -> bool {
    ip == IpAddr::V4(Ipv4Addr::LOCALHOST) || ip == IpAddr::V6(Ipv6Addr::LOCALHOST)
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

#[cfg(feature = "mcp-http")]
fn init_mcp_http_bridge(
    container: &AppContainer,
    state: &Arc<ServerState>,
    enable_mcp_apps: bool,
) -> Result<Arc<prompt2aws_mcp::McpHttpBridge>, String> {
    let mcp_http_token = prompt2aws_server::generate_mcp_http_token()?;
    let ws_fs = container.workspace_fs.clone();
    let export_writer: prompt2aws_mcp::ExportWriteFn = Arc::new(move |rel, bytes| {
        ws_fs
            .write_bytes_atomic(rel, bytes)
            .map_err(|e| e.to_string())
    });
    let mut cfg = prompt2aws_mcp::McpHttpConfig::new(container.workspace_fs.root());
    cfg.enable_mcp_apps = enable_mcp_apps;
    let bridge = Arc::new(
        prompt2aws_mcp::McpHttpBridge::new(container.services(), export_writer, cfg)
            .map_err(|err| format!("failed initializing MCP HTTP bridge: {err}"))?,
    );
    state.enable_mcp_http(Arc::clone(&bridge), mcp_http_token);
    Ok(bridge)
}

async fn graceful_cleanup(
    shutdown_tx: &watch::Sender<bool>,
    wal_handle: JoinHandle<()>,
    #[cfg(feature = "mcp-http")] mcp_bridge: Option<Arc<prompt2aws_mcp::McpHttpBridge>>,
    workspace_root: &std::path::Path,
    descriptor: Option<&LoopbackRuntimeDescriptor>,
) {
    let _ = shutdown_tx.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(2), wal_handle).await;
    #[cfg(feature = "mcp-http")]
    if let Some(bridge) = mcp_bridge {
        bridge.shutdown_and_await().await;
    }
    if let Some(desc) = descriptor {
        if let Err(err) = remove_runtime_descriptor_if_owner(workspace_root, desc) {
            log_redacted_stderr(
                "WARN",
                "server",
                &format!("failed cleaning up runtime descriptor on shutdown: {err}"),
            );
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = ServerArgs::parse();

    #[cfg(not(feature = "mcp-http"))]
    if args.enable_mcp_http {
        log_redacted_stderr(
            "ERROR",
            "server",
            "--enable-mcp-http requires prompt2aws-server to be compiled with Cargo feature 'mcp-http'",
        );
        return ExitCode::from(2);
    }

    if args.enable_mcp_apps && !args.enable_mcp_http {
        log_redacted_stderr(
            "WARN",
            "server",
            "--enable-mcp-apps has no effect unless --enable-mcp-http is enabled",
        );
    }

    let mut cfg = P2aConfig::default().with_env_overrides();
    cfg.bind_host = args.host;
    cfg.port = args.port;
    if let Some(ws) = args.workspace {
        cfg.workspace_dir = ws;
    }
    if let Some(db) = args.db {
        cfg.db_path = db;
    }
    if let Some(cat) = args.catalog {
        cfg.catalog_dir = Some(cat);
    }

    let addr = match parse_bind_socket_addr(&cfg.bind_host, cfg.port) {
        Ok(a) => a,
        Err(err) => {
            log_redacted_stderr("ERROR", "server", &err);
            return ExitCode::from(2);
        }
    };
    if args.enable_mcp_http && !is_strict_loopback_ip(addr.ip()) {
        log_redacted_stderr(
            "ERROR",
            "server",
            "--enable-mcp-http strictly requires a loopback bind host (127.0.0.1 or ::1)",
        );
        return ExitCode::from(2);
    }

    let container = match AppContainer::build(AppContainerConfig::from_p2a_config(cfg)) {
        Ok(c) => c,
        Err(err) => {
            log_redacted_stderr("ERROR", "server", &err.to_string());
            return ExitCode::from(2);
        }
    };

    let token = match generate_session_token() {
        Ok(t) => t,
        Err(err) => {
            log_redacted_stderr("ERROR", "server", &err);
            return ExitCode::from(2);
        }
    };
    let state = ServerState::new(container.services(), token, args.web_dir);

    #[cfg(feature = "mcp-http")]
    let mcp_bridge = if args.enable_mcp_http {
        match init_mcp_http_bridge(&container, &state, args.enable_mcp_apps) {
            Ok(b) => Some(b),
            Err(err) => {
                log_redacted_stderr("ERROR", "server", &err);
                return ExitCode::from(2);
            }
        }
    } else {
        None
    };

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let wal_handle = prompt2aws_server::workbench::wal_watcher::spawn_wal_watcher(
        Arc::clone(&state),
        shutdown_rx,
    );
    let app = build_router(Arc::clone(&state));

    let listener = match TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(err) => {
            log_redacted_stderr("ERROR", "server", &format!("failed binding {addr}: {err}"));
            graceful_cleanup(
                &shutdown_tx,
                wal_handle,
                #[cfg(feature = "mcp-http")]
                mcp_bridge,
                container.workspace_fs.root(),
                None,
            )
            .await;
            return ExitCode::from(2);
        }
    };
    let bound = listener.local_addr().unwrap_or(addr);

    let persisted_descriptor = if is_strict_loopback_ip(bound.ip()) {
        let desc_res = generate_instance_id(std::process::id()).and_then(|instance_id| {
            let desc = build_runtime_descriptor(
                container.workspace_fs.root(),
                bound,
                args.enable_mcp_http,
                &instance_id,
                unix_now_secs(),
            )?;
            persist_runtime_descriptor_with(&desc, |rel, bytes| {
                container
                    .workspace_fs
                    .write_bytes_atomic(rel, bytes)
                    .map_err(|e| e.to_string())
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
                log_redacted_stderr(
                    "ERROR",
                    "server",
                    &format!("failed persisting loopback runtime descriptor: {err}"),
                );
                graceful_cleanup(
                    &shutdown_tx,
                    wal_handle,
                    #[cfg(feature = "mcp-http")]
                    mcp_bridge,
                    container.workspace_fs.root(),
                    None,
                )
                .await;
                return ExitCode::from(2);
            }
        }
    } else {
        log_redacted_stderr(
            "WARN",
            "server",
            "skipping .prompt2aws/server-runtime.json because bind address is not loopback",
        );
        None
    };

    log_redacted_stderr(
        "INFO",
        "server",
        &format!("prompt2aws-server listening on http://{bound} (local-only)"),
    );
    if args.enable_mcp_http {
        log_redacted_stderr(
            "INFO",
            "server",
            &format!(
                "MCP Streamable HTTP endpoint enabled at http://{bound}/mcp (protocol 2026-07-28; mcp_apps_enabled={}; auth: Authorization: Bearer <mcp_http_token> or X-P2A-Mcp-Token; isolated 256-bit mcp_http_token is held in memory only and omitted from .prompt2aws/server-runtime.json, Web HTML bootstrap, and telemetry logs)",
                args.enable_mcp_apps
            ),
        );
    }

    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await;
    graceful_cleanup(
        &shutdown_tx,
        wal_handle,
        #[cfg(feature = "mcp-http")]
        mcp_bridge,
        container.workspace_fs.root(),
        persisted_descriptor.as_ref(),
    )
    .await;

    if let Err(err) = serve_result {
        log_redacted_stderr(
            "ERROR",
            "server",
            &format!("server exited with error: {err}"),
        );
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
}
