//! Binary entrypoint for `prompt2aws-server` (binds strictly to `127.0.0.1` by default).

use std::process::ExitCode;
use std::sync::Arc;

use clap::Parser;
use p2a_infrastructure::{log_redacted_stderr, AppContainer, AppContainerConfig, P2aConfig};
use prompt2aws_server::cli_args::ServerArgs;
use prompt2aws_server::{preflight_server_startup, run_server_with_services, ServerRuntimeDeps};

#[tokio::main]
async fn main() -> ExitCode {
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

    let ws_fs = container.workspace_fs.clone();
    let deps = ServerRuntimeDeps {
        services: container.services(),
        workspace_root: container.workspace_fs.root().to_path_buf(),
        write_workspace_bytes: Arc::new(move |rel, bytes| {
            ws_fs
                .write_bytes_atomic(rel, bytes)
                .map_err(|e| e.to_string())
        }),
        log_stderr: log_redacted_stderr,
    };
    run_server_with_services(args, deps).await
}
