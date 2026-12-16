//! Background WAL watcher spawn & loopback runtime descriptor lifecycle (`S4-1`).

use std::net::SocketAddr;
use std::path::Path;
#[cfg(feature = "mcp-http")]
use std::sync::Arc;
use std::time::Duration;

use p2a_application::{
    AppServices, LoopbackRuntimeDescriptor, MAX_RUNTIME_DESCRIPTOR_BYTES,
    RUNTIME_DESCRIPTOR_REL_PATH,
};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::cli_args::ServerArgs;
use crate::runtime_descriptor::{build_runtime_descriptor, generate_instance_id};
use crate::state::unix_now_secs;

use super::preflight_bind::{is_strict_loopback_ip, BoundServerContext};
use super::ServerRuntimeDeps;

/// Active background tasks & persisted loopback descriptor cleaned up on graceful shutdown.
pub(crate) struct BackgroundWorkers {
    shutdown_tx: watch::Sender<bool>,
    wal_handle: JoinHandle<()>,
    #[cfg(feature = "mcp-http")]
    mcp_bridge: Option<Arc<prompt2aws_mcp::McpHttpBridge>>,
    persisted_descriptor: Option<LoopbackRuntimeDescriptor>,
}

impl BackgroundWorkers {
    /// Signals background workers to exit, awaits WAL/MCP bridge drain, and removes owned descriptor.
    pub(crate) async fn shutdown(self, services: &AppServices, log: fn(&str, &str, &str)) {
        let _ = self.shutdown_tx.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(2), self.wal_handle).await;
        #[cfg(feature = "mcp-http")]
        if let Some(bridge) = self.mcp_bridge {
            bridge.shutdown_and_await().await;
        }
        if let Some(desc) = self.persisted_descriptor.as_ref() {
            if let Err(err) = services
                .proposal_workflow()
                .handoff()
                .remove_descriptor_if_owner(desc)
            {
                log(
                    "WARN",
                    "server",
                    &format!("failed cleaning up runtime descriptor on shutdown: {err}"),
                );
            }
        }
    }
}

/// Spawns the WAL watcher background task and persists the loopback runtime descriptor.
pub(crate) async fn spawn_background_workers(
    args: &ServerArgs,
    deps: &ServerRuntimeDeps,
    ctx: &mut BoundServerContext,
) -> Result<BackgroundWorkers, String> {
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let wal_handle = crate::workbench::wal_watcher::spawn_wal_watcher(
        ctx.state.app.clone(),
        ctx.state.sse_hub.clone(),
        shutdown_rx,
    );
    #[cfg(feature = "mcp-http")]
    let mcp_bridge = ctx.mcp_bridge.take();

    let persisted_descriptor = if is_strict_loopback_ip(ctx.bound.ip()) {
        match persist_loopback_descriptor(args, deps, ctx.bound) {
            Ok(desc) => {
                #[cfg(feature = "mcp-http")]
                if let Some(ref bridge) = mcp_bridge {
                    bridge.set_runtime_descriptor(desc.clone());
                }
                Some(desc)
            }
            Err(err) => {
                let workers = BackgroundWorkers {
                    shutdown_tx,
                    wal_handle,
                    #[cfg(feature = "mcp-http")]
                    mcp_bridge,
                    persisted_descriptor: None,
                };
                workers.shutdown(&deps.services, deps.log_stderr).await;
                return Err(format!(
                    "failed persisting loopback runtime descriptor: {err}"
                ));
            }
        }
    } else {
        (deps.log_stderr)(
            "WARN",
            "server",
            "skipping .prompt2aws/server-runtime.json because bind address is not loopback",
        );
        None
    };

    Ok(BackgroundWorkers {
        shutdown_tx,
        wal_handle,
        #[cfg(feature = "mcp-http")]
        mcp_bridge,
        persisted_descriptor,
    })
}

fn persist_loopback_descriptor(
    args: &ServerArgs,
    deps: &ServerRuntimeDeps,
    bound: SocketAddr,
) -> Result<LoopbackRuntimeDescriptor, String> {
    let handoff = deps.services.proposal_workflow().handoff();
    let instance_id = generate_instance_id(std::process::id(), &deps.services.auth_model())?;
    let desc = build_runtime_descriptor(
        &deps.workspace_root,
        bound,
        args.enable_mcp_http,
        &instance_id,
        unix_now_secs(),
    )?;
    if handoff.has_descriptor_store() {
        handoff.write_descriptor(&desc).map_err(|e| e.to_string())?;
    } else {
        let pretty = desc.to_pretty_json().map_err(|e| e.to_string())?;
        if pretty.len() > MAX_RUNTIME_DESCRIPTOR_BYTES {
            return Err("serialized runtime descriptor exceeds 16 KiB limit".to_string());
        }
        (deps.write_workspace_bytes)(Path::new(RUNTIME_DESCRIPTOR_REL_PATH), pretty.as_bytes())?;
    }
    Ok(desc)
}
