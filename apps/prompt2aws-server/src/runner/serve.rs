//! HTTP listener serving loop, startup URL banners, and OS graceful shutdown signal (`S4-1`).

use std::future::Future;
use std::net::SocketAddr;

use axum::Router;
use tokio::net::TcpListener;

use crate::cli_args::{format_web_canvas_url, ServerArgs};

/// Logs startup banners and serves the Axum [`Router`] until `shutdown` resolves.
pub(crate) async fn serve_with_graceful_shutdown<F>(
    listener: TcpListener,
    app: Router,
    bound: SocketAddr,
    args: &ServerArgs,
    shutdown: F,
    log: fn(&str, &str, &str),
) -> Result<(), std::io::Error>
where
    F: Future<Output = ()> + Send + 'static,
{
    log_startup_banners(bound, args, log);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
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

pub(crate) async fn shutdown_signal() {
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
