//! Binary entrypoint for `prompt2aws-server` (binds strictly to `127.0.0.1` by default, supports
//! zero-data-loss WAL-checkpointed graceful restart after self-update, `v0.2.0`).

use std::ffi::OsString;
use std::process::ExitCode;

use clap::Parser;
use p2a_infrastructure::{
    cleanup_stale_update_staging, log_redacted_stderr, spawn_replacement_executable, AppContainer,
    AppContainerConfig, P2aConfig,
};
use prompt2aws_server::cli_args::ServerArgs;
use prompt2aws_server::{preflight_server_startup, run_server_with_restart, ServerRuntimeDeps};

#[tokio::main]
async fn main() -> ExitCode {
    let startup_exe = std::env::current_exe().ok();
    let startup_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(ref exe) = startup_exe {
        cleanup_stale_update_staging(exe);
    }

    let args = ServerArgs::parse();
    if let Err(err) = preflight_server_startup(&args, log_redacted_stderr) {
        log_redacted_stderr("ERROR", "server", &err);
        return ExitCode::from(2);
    }

    let mut cfg = P2aConfig::default().with_env_overrides();
    cfg.bind_host = args.host.clone();
    cfg.port = args.port;
    if let Some(ws) = args.workspace.clone() {
        cfg.workspace_dir = ws;
    }
    if let Some(db) = args.db.clone() {
        cfg.db_path = db;
    }
    if let Some(cat) = args.catalog.clone() {
        cfg.catalog_dir = Some(cat);
    }

    let container = match AppContainer::build(AppContainerConfig::from_p2a_config(cfg)) {
        Ok(c) => c,
        Err(err) => {
            log_redacted_stderr("ERROR", "server", &err.to_string());
            return ExitCode::from(2);
        }
    };

    let deps = ServerRuntimeDeps {
        services: container.services(),
        workspace_root: container.workspace_root().to_path_buf(),
        write_workspace_bytes: container.workspace_bytes_writer(),
        log_stderr: log_redacted_stderr,
    };
    let outcome = run_server_with_restart(args, deps).await;
    if !outcome.restart_requested {
        return outcome.exit_code;
    }

    log_redacted_stderr(
        "INFO",
        "server",
        "checkpointing SQLite WAL before graceful self-update restart...",
    );
    if let Err(err) = container.checkpoint_wal_truncate() {
        log_redacted_stderr(
            "WARN",
            "server",
            &format!("WAL checkpoint warning before restart: {err}"),
        );
    }
    drop(container);

    if let Some(exe) = startup_exe {
        match spawn_replacement_executable(&exe, &startup_args) {
            Ok(pid) => {
                log_redacted_stderr(
                    "INFO",
                    "server",
                    &format!("spawned updated prompt2aws-server (pid {pid}); exiting old process"),
                );
                ExitCode::SUCCESS
            }
            Err(err) => {
                log_redacted_stderr(
                    "ERROR",
                    "server",
                    &format!(
                        "updated binaries installed, but automatic relaunch failed ({err}); start prompt2aws-server manually"
                    ),
                );
                ExitCode::from(2)
            }
        }
    } else {
        log_redacted_stderr(
            "WARN",
            "server",
            "updated binaries installed; unable to resolve current executable for automatic relaunch",
        );
        ExitCode::SUCCESS
    }
}
