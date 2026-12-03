//! Binary entrypoint for `prompt2aws-mcp` (strict JSON-RPC 2.0 over `stdio`, logs on `stderr`).

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::Parser;
use p2a_infrastructure::{log_redacted_stderr, P2aConfig, RuntimeWiring};
use prompt2aws_mcp::McpSession;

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
}

fn main() -> ExitCode {
    let args = McpArgs::parse();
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

    let wiring = match RuntimeWiring::initialize(cfg) {
        Ok(w) => Arc::new(w),
        Err(err) => {
            log_redacted_stderr("ERROR", "mcp", &err.to_string());
            return ExitCode::from(2);
        }
    };

    log_redacted_stderr("INFO", "mcp", "prompt2aws-mcp stdio transport ready");
    let mut session = McpSession::new(wiring);
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else {
            break;
        };
        if let Some(reply) = session.handle_line(&line) {
            if writeln!(stdout, "{reply}").is_err() || stdout.flush().is_err() {
                break;
            }
        }
    }
    ExitCode::SUCCESS
}
