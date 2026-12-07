//! Binary entrypoint for `prompt2aws-server` (binds strictly to `127.0.0.1` by default).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use p2a_infrastructure::{
    log_redacted_stderr, AppContainer, AppContainerConfig, P2aConfig, DEFAULT_BIND_HOST,
    DEFAULT_SERVER_PORT,
};
use prompt2aws_server::{build_router, generate_session_token, ServerState};
use tokio::net::TcpListener;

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
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = ServerArgs::parse();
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

    let container = match AppContainer::build(AppContainerConfig::from_p2a_config(cfg.clone())) {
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
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let wal_handle = prompt2aws_server::workbench::wal_watcher::spawn_wal_watcher(
        std::sync::Arc::clone(&state),
        shutdown_rx,
    );
    let app = build_router(state);

    let addr: SocketAddr = match format!("{}:{}", cfg.bind_host, cfg.port).parse() {
        Ok(a) => a,
        Err(err) => {
            log_redacted_stderr("ERROR", "server", &format!("invalid bind address: {err}"));
            let _ = shutdown_tx.send(true);
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), wal_handle).await;
            return ExitCode::from(2);
        }
    };

    let listener = match TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(err) => {
            log_redacted_stderr("ERROR", "server", &format!("failed binding {addr}: {err}"));
            let _ = shutdown_tx.send(true);
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), wal_handle).await;
            return ExitCode::from(2);
        }
    };
    let bound = listener.local_addr().unwrap_or(addr);
    log_redacted_stderr(
        "INFO",
        "server",
        &format!("prompt2aws-server listening on http://{bound} (local-only)"),
    );

    if let Err(err) = axum::serve(listener, app).await {
        log_redacted_stderr(
            "ERROR",
            "server",
            &format!("server exited with error: {err}"),
        );
        let _ = shutdown_tx.send(true);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), wal_handle).await;
        return ExitCode::from(2);
    }
    let _ = shutdown_tx.send(true);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), wal_handle).await;
    ExitCode::SUCCESS
}
