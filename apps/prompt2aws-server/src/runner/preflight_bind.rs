//! Startup preflight checks, MCP HTTP bridge init, and loopback TCP binding (`S4-1`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
#[cfg(feature = "mcp-http")]
use std::path::Path;
use std::sync::Arc;

#[cfg(feature = "mcp-http")]
use p2a_application::AppServices;
use tokio::net::TcpListener;

#[cfg(feature = "mcp-http")]
use crate::cli_args::build_mcp_http_config;
use crate::cli_args::{
    describe_addr_in_use, resolve_effective_web_dir, validate_server_args, ServerArgs,
};
use crate::middleware::generate_token_256_from_auth;
#[cfg(feature = "mcp-http")]
use crate::state::token_state::{load_mcp_http_token_from_env, load_mcp_http_token_from_file};
use crate::state::ServerState;
#[cfg(feature = "mcp-http")]
use crate::state::{McpBridgeState, McpTokenSource};

use super::ServerRuntimeDeps;

/// Bound listener, initialized [`ServerState`], and optional MCP HTTP bridge produced by [`preflight_and_bind`].
pub(crate) struct BoundServerContext {
    pub(crate) state: ServerState,
    pub(crate) listener: TcpListener,
    pub(crate) bound: SocketAddr,
    #[cfg(feature = "mcp-http")]
    pub(crate) mcp_bridge: Option<Arc<prompt2aws_mcp::McpHttpBridge>>,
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

/// Runs startup preflight, mints CSPRNG session credentials, initializes optional MCP bridge,
/// and binds the loopback HTTP [`TcpListener`].
pub(crate) async fn preflight_and_bind(
    args: &ServerArgs,
    deps: &ServerRuntimeDeps,
) -> Result<BoundServerContext, String> {
    let log = deps.log_stderr;
    let addr = preflight_server_startup(args, log)?;
    let token = generate_token_256_from_auth(&deps.services.auth_model())?;
    let effective_web_dir = resolve_effective_web_dir(args.web_dir.clone());

    let state = ServerState::build(Arc::clone(&deps.services), token, effective_web_dir);
    state.app.set_workspace_root(deps.workspace_root.clone());
    if let Err(err) = state.app.resolve_policy_budget_usd() {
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
        Some(init_mcp_http_bridge(deps, &state.mcp_bridge, args)?)
    } else {
        None
    };

    let listener = match bind_with_auto_port(addr, args, deps).await {
        Ok(l) => l,
        Err(err) => {
            #[cfg(feature = "mcp-http")]
            if let Some(bridge) = mcp_bridge {
                bridge.shutdown_and_await().await;
            }
            return Err(err);
        }
    };
    let bound = listener.local_addr().unwrap_or(addr);
    state.mcp_bridge.set_bound_port(bound.port());

    Ok(BoundServerContext {
        state,
        listener,
        bound,
        #[cfg(feature = "mcp-http")]
        mcp_bridge,
    })
}

async fn bind_with_auto_port(
    addr: SocketAddr,
    args: &ServerArgs,
    deps: &ServerRuntimeDeps,
) -> Result<TcpListener, String> {
    match TcpListener::bind(addr).await {
        Ok(l) => Ok(l),
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
            let hint = describe_addr_in_use(&deps.services.proposal_workflow().handoff(), addr);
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

#[cfg(feature = "mcp-http")]
fn resolve_mcp_http_token(
    services: &AppServices,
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
    let tok = generate_token_256_from_auth(&services.auth_model())?;
    Ok((tok, McpTokenSource::Generated))
}

#[cfg(feature = "mcp-http")]
fn init_mcp_http_bridge(
    deps: &ServerRuntimeDeps,
    mcp_state: &McpBridgeState,
    args: &ServerArgs,
) -> Result<Arc<prompt2aws_mcp::McpHttpBridge>, String> {
    let (mcp_http_token, source) = resolve_mcp_http_token(
        &deps.services,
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
    mcp_state.enable_mcp_http_with_source(
        Arc::clone(&bridge),
        mcp_http_token,
        source,
        args.enable_mcp_apps,
    );
    Ok(bridge)
}
