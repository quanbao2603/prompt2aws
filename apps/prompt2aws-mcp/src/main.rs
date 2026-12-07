//! Binary entrypoint for `prompt2aws-mcp` (strict JSON-RPC 2.0 over `stdio`, logs on `stderr`).
//!
//! Single Composition Root for the MCP binary (`AGENTS.md` §16.0): ONLY `main.rs` imports
//! `p2a_infrastructure::AppContainer` and injects `Arc<AppServices>` + workspace export writer
//! into `McpSession`.

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::Parser;
use p2a_infrastructure::{log_redacted_stderr, AppContainer, AppContainerConfig, P2aConfig};
use prompt2aws_mcp::{
    json_rpc_line_too_long_error, parse_toolset_spec, read_bounded_line, BoundedLine,
    ExportWriteFn, McpSession, McpSessionConfig, MAX_MCP_LINE_BYTES,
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
    if let Some(ws) = args.workspace {
        cfg.workspace_dir = ws;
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

    log_redacted_stderr("INFO", "mcp", "prompt2aws-mcp stdio transport ready");
    let mut session = McpSession::with_config(
        container.services(),
        export_writer,
        Some(runtime.handle().clone()),
        McpSessionConfig {
            read_only: args.read_only,
            enabled_toolsets,
        },
    );
    let stdin = io::stdin();
    let mut stdin_lock = stdin.lock();
    let mut stdout = io::stdout().lock();

    loop {
        match read_bounded_line(&mut stdin_lock, MAX_MCP_LINE_BYTES) {
            Ok(BoundedLine::Eof) => break,
            Ok(BoundedLine::TooLong) => {
                let err_reply = json_rpc_line_too_long_error(MAX_MCP_LINE_BYTES);
                if writeln!(stdout, "{err_reply}").is_err() || stdout.flush().is_err() {
                    break;
                }
            }
            Ok(BoundedLine::Line(line)) => {
                if let Some(reply) = session.handle_line(&line) {
                    if writeln!(stdout, "{reply}").is_err() || stdout.flush().is_err() {
                        break;
                    }
                }
            }
            Err(err) => {
                log_redacted_stderr("ERROR", "mcp", &format!("stdin read error: {err}"));
                break;
            }
        }
    }
    ExitCode::SUCCESS
}
