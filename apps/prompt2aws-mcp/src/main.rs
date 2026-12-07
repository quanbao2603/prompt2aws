//! Binary entrypoint for `prompt2aws-mcp` (bounded async JSON-RPC 2.0 over `stdio`, logs on `stderr`).
//!
//! Single Composition Root for the MCP binary (`AGENTS.md` §16.0): ONLY `main.rs` imports
//! `p2a_infrastructure::AppContainer` and injects `Arc<AppServices>` + workspace export writer
//! into `McpSession`.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::Parser;
use p2a_infrastructure::{log_redacted_stderr, AppContainer, AppContainerConfig, P2aConfig};
use prompt2aws_mcp::{
    parse_toolset_spec, run_bounded_stdio_transport, ExportWriteFn, McpSession, McpSessionConfig,
    McpTransportConfig, DEFAULT_DEADLINE_SECS, DEFAULT_MAX_ACTIVE,
};

#[derive(Debug, Parser)]
#[command(
    name = "prompt2aws-mcp",
    version,
    about = "Model Context Protocol (MCP) stdio server for prompt2aws"
)]
struct McpArgs {
    /// Workspace root allowlist for safe artifact exports.
    #[arg(long)]
    workspace: Option<PathBuf>,
    /// SQLite database path shared safely via WAL + CAS with CLI and Web Server.
    #[arg(long)]
    db: Option<PathBuf>,
    /// Optional synced AWS icon catalog directory.
    #[arg(long)]
    catalog: Option<PathBuf>,
    /// Enforce pre-dispatch read-only execution policy (blocks workspace/DB mutations).
    #[arg(long, default_value_t = false)]
    read_only: bool,
    /// Enabled toolsets (`all` or comma-separated: core,workbench,eca,ai,lifecycle).
    #[arg(long, default_value = "all")]
    toolsets: String,
    /// Maximum concurrent active tool/resource/prompt workers (`1..=16`).
    #[arg(long, default_value_t = DEFAULT_MAX_ACTIVE as u16, value_parser = clap::value_parser!(u16).range(1..=16))]
    max_active: u16,
    /// Per-request execution deadline in seconds (`5..=600`).
    #[arg(long, default_value_t = DEFAULT_DEADLINE_SECS, value_parser = clap::value_parser!(u64).range(5..=600))]
    deadline_secs: u64,
}

fn main() -> ExitCode {
    let args = McpArgs::parse();
    let enabled_toolsets = match parse_toolset_spec(&args.toolsets) {
        Ok(set) => set,
        Err(err) => {
            log_redacted_stderr("ERROR", "mcp", &err);
            return ExitCode::from(2);
        }
    };

    let mut cfg = P2aConfig::default().with_env_overrides();
    let env_db_set = std::env::var_os("P2A_DB_PATH").is_some_and(|v| !v.is_empty());
    if let Some(ws) = args.workspace {
        cfg.workspace_dir = ws;
        if args.db.is_none() && !env_db_set {
            cfg.db_path = cfg
                .workspace_dir
                .join(".prompt2aws")
                .join("prompt2aws.sqlite");
        }
    }
    if let Some(db) = args.db {
        cfg.db_path = db;
    }
    if let Some(cat) = args.catalog {
        cfg.catalog_dir = Some(cat);
    }

    let container = match AppContainer::build(AppContainerConfig::from_p2a_config(cfg)) {
        Ok(c) => c,
        Err(err) => {
            log_redacted_stderr("ERROR", "mcp", &err.to_string());
            return ExitCode::from(2);
        }
    };

    let workspace_fs = container.workspace_fs.clone();
    let export_writer: ExportWriteFn = Arc::new(move |rel, bytes| {
        workspace_fs
            .write_bytes_atomic(rel, bytes)
            .map_err(|e| e.to_string())
    });

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            log_redacted_stderr(
                "ERROR",
                "mcp",
                &format!("failed creating Tokio runtime: {err}"),
            );
            return ExitCode::from(2);
        }
    };

    let session = McpSession::with_config(
        container.services(),
        export_writer,
        Some(runtime.handle().clone()),
        McpSessionConfig {
            read_only: args.read_only,
            enabled_toolsets,
        },
    );
    log_redacted_stderr("INFO", "mcp", "prompt2aws-mcp stdio transport ready");

    let transport_cfg = McpTransportConfig {
        max_active: args.max_active as usize,
        deadline_secs: args.deadline_secs,
        ..Default::default()
    };
    if let Err(err) = runtime.block_on(run_bounded_stdio_transport(
        session.shared_state(),
        transport_cfg,
    )) {
        log_redacted_stderr("ERROR", "mcp", &format!("stdio transport error: {err}"));
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
