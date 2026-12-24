//! Multicall entrypoints (`prompt2aws mcp` and `prompt2aws serve`) (`ADR-021`, `P2-1`).
//!
//! Preserves standalone `prompt2aws-mcp` and `prompt2aws-server` binaries for Gate 11D
//! while routing `prompt2aws mcp` and `prompt2aws serve` through `composition_builders::build_multicall_deps` (Gate 2).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use clap::Args;
use p2a_application::AppServices;
use prompt2aws_mcp::{
    load_workspace_policy, parse_tool_profile, parse_toolset_spec, run_bounded_stdio_transport,
    ExportWriteFn, McpSession, McpSessionConfig, McpTransportConfig, ToolProfile, ToolToolset,
    DEFAULT_DEADLINE_SECS, DEFAULT_MAX_ACTIVE,
};
use prompt2aws_server::cli_args::ServerArgs;
use prompt2aws_server::{
    preflight_server_startup, run_server_with_services, ServerRuntimeDeps, WorkspaceBytesWriteFn,
};

use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::build_writable_runtime;
use crate::composition_builders::redacted_stderr_logger;

pub struct McpMulticallConfig {
    pub read_only: bool,
    pub enabled_toolsets: BTreeSet<ToolToolset>,
    pub tool_profile: ToolProfile,
    pub max_active: u16,
    pub deadline_secs: u64,
    pub enable_mcp_apps: bool,
}

#[derive(Debug, Args)]
pub struct McpMulticallArgs {
    /// Enforce pre-dispatch read-only execution policy (blocks workspace/DB mutations).
    #[arg(long, default_value_t = false)]
    pub read_only: bool,
    /// Enabled toolsets (`all` or comma-separated: core,workbench,eca,ai,lifecycle).
    #[arg(long, default_value = "all")]
    pub toolsets: String,
    /// Pre-curated context-saving tool profile (`full`, `minimal`, `reviewer`, `architect`, `iac`).
    #[arg(long, default_value = "full")]
    pub profile: String,
    /// Maximum concurrent active tool/resource/prompt workers (`1..=16`).
    #[arg(long, default_value_t = DEFAULT_MAX_ACTIVE as u16, value_parser = clap::value_parser!(u16).range(1..=16))]
    pub max_active: u16,
    /// Per-request execution deadline in seconds (`5..=600`).
    #[arg(long, default_value_t = DEFAULT_DEADLINE_SECS, value_parser = clap::value_parser!(u64).range(5..=600))]
    pub deadline_secs: u64,
    /// Opt-in advertisement and serving of read-only MCP Apps UI resources (`io.modelcontextprotocol/ui`).
    #[arg(long, default_value_t = false)]
    pub enable_mcp_apps: bool,
}

#[derive(Debug, Args)]
pub struct ServeMulticallArgs {
    /// Bind host (default 127.0.0.1; never exposes LAN by default).
    #[arg(long, default_value = "127.0.0.1")]
    pub host: String,
    /// Bind port (0 selects an ephemeral loopback port).
    #[arg(long, default_value_t = 47831)]
    pub port: u16,
    /// Fall back to an ephemeral loopback port (`:0`) if the configured port is already in use.
    #[arg(long, default_value_t = false)]
    pub auto_port: bool,
    /// Optional built frontend/web static assets directory.
    #[arg(long)]
    pub web_dir: Option<std::path::PathBuf>,
    /// Optional initial document ID for `#doc=<id>` Web Canvas deep-link URL output.
    #[arg(long)]
    pub doc: Option<String>,
    /// Print the full loopback Web Canvas URL (`#doc=<id>`) to stderr after bind.
    #[arg(long, default_value_t = false)]
    pub print_url: bool,
    /// Enable optional loopback Streamable HTTP POST /mcp endpoint.
    #[arg(long, default_value_t = false)]
    pub enable_mcp_http: bool,
    /// Enable opt-in legacy 2025-06-18 / 2025-03-26 Streamable HTTP endpoints (`--enable-mcp-http`).
    #[arg(long, default_value_t = false)]
    pub enable_mcp_http_legacy: bool,
    /// Enable opt-in MCP Apps UI resources when `--enable-mcp-http` is active.
    #[arg(long, default_value_t = false)]
    pub enable_mcp_apps: bool,
    /// Load 64-char hex `mcp_http_token` from named environment variable (`--enable-mcp-http`).
    #[arg(long)]
    pub mcp_http_token_env: Option<String>,
    /// Load 64-char hex `mcp_http_token` from bounded 0600 non-symlink file (`--enable-mcp-http`).
    #[arg(long)]
    pub mcp_http_token_file: Option<std::path::PathBuf>,
    /// Curated MCP tool profile when `--enable-mcp-http` is active.
    #[arg(long, default_value = "full")]
    pub mcp_profile: String,
    /// Comma-separated MCP toolsets when `--enable-mcp-http` is active.
    #[arg(long, default_value = "all")]
    pub mcp_toolsets: String,
    /// Expose MCP HTTP tools in strictly read-only mode when `--enable-mcp-http` is active.
    #[arg(long, default_value_t = false)]
    pub mcp_read_only: bool,
    /// Bounded max concurrent active MCP HTTP requests (`1..=16`).
    #[arg(long)]
    pub mcp_max_active: Option<usize>,
    /// Bounded per-request MCP HTTP deadline in seconds (`5..=600`).
    #[arg(long)]
    pub mcp_deadline_secs: Option<u64>,
}

pub fn run_mcp_multicall(args: McpMulticallArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let enabled_toolsets = parse_toolset_spec(&args.toolsets).map_err(CliFailure::usage)?;
    let tool_profile = parse_tool_profile(&args.profile).map_err(CliFailure::usage)?;
    let (services, workspace_root, export_writer) =
        build_writable_runtime(global)?.into_multicall_parts();
    execute_mcp_session(
        services,
        workspace_root,
        export_writer,
        McpMulticallConfig {
            read_only: args.read_only,
            enabled_toolsets,
            tool_profile,
            max_active: args.max_active,
            deadline_secs: args.deadline_secs,
            enable_mcp_apps: args.enable_mcp_apps,
        },
    )
}

pub fn run_serve_multicall(
    args: ServeMulticallArgs,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let server_args = ServerArgs {
        host: args.host,
        port: args.port,
        auto_port: args.auto_port,
        workspace: global.workspace.clone(),
        db: global.db.clone(),
        catalog: global.catalog.clone(),
        web_dir: args.web_dir,
        doc: args.doc,
        print_url: args.print_url,
        enable_mcp_http: args.enable_mcp_http,
        enable_mcp_http_legacy: args.enable_mcp_http_legacy,
        enable_mcp_apps: args.enable_mcp_apps,
        mcp_http_token_env: args.mcp_http_token_env,
        mcp_http_token_file: args.mcp_http_token_file,
        mcp_profile: args.mcp_profile,
        mcp_toolsets: args.mcp_toolsets,
        mcp_read_only: args.mcp_read_only,
        mcp_max_active: args.mcp_max_active,
        mcp_deadline_secs: args.mcp_deadline_secs,
    };
    let _ = preflight_server_startup(&server_args, redacted_stderr_logger)
        .map_err(CliFailure::usage)?;
    let (services, workspace_root, write_workspace_bytes) =
        build_writable_runtime(global)?.into_multicall_parts();
    execute_serve_session(
        server_args,
        services,
        workspace_root,
        write_workspace_bytes,
        redacted_stderr_logger,
    )
}

pub(crate) fn execute_serve_session(
    server_args: ServerArgs,
    services: Arc<AppServices>,
    workspace_root: PathBuf,
    write_workspace_bytes: WorkspaceBytesWriteFn,
    log_stderr: fn(&str, &str, &str),
) -> Result<(), CliFailure> {
    let _ = preflight_server_startup(&server_args, log_stderr).map_err(CliFailure::usage)?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|err| CliFailure::runtime(format!("failed creating Tokio runtime: {err}")))?;
    let deps = ServerRuntimeDeps {
        services,
        workspace_root,
        write_workspace_bytes,
        log_stderr,
    };
    let code = rt.block_on(run_server_with_services(server_args, deps));
    if code == std::process::ExitCode::SUCCESS {
        Ok(())
    } else {
        Err(CliFailure::usage(
            "SERVER_STARTUP_FAILED: prompt2aws serve exited with non-zero status; check stderr diagnostics",
        )
        .with_error_code("SERVER_STARTUP_FAILED"))
    }
}

pub(crate) fn execute_mcp_session(
    services: Arc<AppServices>,
    workspace_root: PathBuf,
    export_writer: ExportWriteFn,
    cfg_in: McpMulticallConfig,
) -> Result<(), CliFailure> {
    let policy = load_workspace_policy(&services)
        .map_err(|err| CliFailure::runtime(format!("workspace MCP policy failed closed: {err}")))?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|err| CliFailure::runtime(format!("failed creating Tokio runtime: {err}")))?;
    let session = McpSession::with_config(
        services,
        export_writer,
        Some(rt.handle().clone()),
        McpSessionConfig {
            read_only: cfg_in.read_only,
            enabled_toolsets: cfg_in.enabled_toolsets,
            tool_profile: cfg_in.tool_profile,
        },
    )
    .with_workspace_root(workspace_root)
    .with_mcp_apps_enabled(cfg_in.enable_mcp_apps)
    .with_workspace_policy(policy.as_ref())
    .map_err(|err| CliFailure::runtime(format!("effective MCP policy failed closed: {err}")))?;
    eprintln!("INFO [mcp] prompt2aws mcp stdio transport ready");
    let transport_cfg = McpTransportConfig {
        max_active: cfg_in.max_active as usize,
        deadline_secs: cfg_in.deadline_secs,
        ..Default::default()
    };
    rt.block_on(run_bounded_stdio_transport(
        session.shared_state(),
        transport_cfg,
    ))
    .map_err(|err| CliFailure::runtime(format!("stdio transport error: {err}")))
}
