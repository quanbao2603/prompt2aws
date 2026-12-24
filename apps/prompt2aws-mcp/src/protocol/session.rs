//! Per-session handle (`McpSession`) delegating to `McpSharedState` (`S4-2`).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use p2a_application::{
    AppServices, ApplicationError, EffectiveMcpPolicy, LoopbackRuntimeDescriptor,
    WorkspacePolicySpec,
};
use p2a_ports::ApprovalActor;
use serde_json::Value;

use crate::era::{McpSessionConfig, SessionLifecycleState};
use crate::protocol::logging::refresh_workspace_policy_logged;
use crate::rpc_framing::ToolExecError;
use crate::state::{ExportWriteFn, McpSharedState, TrustedWaiverLoaderFn};
use crate::tools::{ToolProfile, ToolToolset};

/// Stateful per-stdio MCP session maintaining lifecycle state, client identity, cancellation, and policy.
pub struct McpSession {
    pub(crate) shared: Arc<McpSharedState>,
    pub(crate) rt_handle: Option<tokio::runtime::Handle>,
    pub(crate) fallback_rt: Option<tokio::runtime::Runtime>,
}

impl std::fmt::Debug for McpSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpSession")
            .field("shared", &self.shared)
            .field("state", &self.lifecycle_state())
            .finish()
    }
}

impl McpSession {
    pub fn new(services: Arc<AppServices>, export_writer: ExportWriteFn) -> Self {
        Self::with_config(services, export_writer, None, McpSessionConfig::default())
    }

    /// Creates an `McpSession` wired to a single process-wide shared Tokio runtime handle.
    pub fn with_runtime_handle(
        services: Arc<AppServices>,
        export_writer: ExportWriteFn,
        rt_handle: tokio::runtime::Handle,
    ) -> Self {
        Self::with_config(
            services,
            export_writer,
            Some(rt_handle),
            McpSessionConfig::default(),
        )
    }

    /// Creates an `McpSession` with explicit runtime handle, `--read-only`, and `--toolsets` policy.
    pub fn with_config(
        services: Arc<AppServices>,
        export_writer: ExportWriteFn,
        rt_handle: Option<tokio::runtime::Handle>,
        config: McpSessionConfig,
    ) -> Self {
        let shared = Arc::new(McpSharedState::new(services, export_writer, config));
        Self {
            shared,
            rt_handle,
            fallback_rt: None,
        }
    }

    pub fn shared_state(&self) -> Arc<McpSharedState> {
        Arc::clone(&self.shared)
    }

    pub fn effective_policy(&self) -> EffectiveMcpPolicy {
        self.shared.effective_policy()
    }

    pub fn with_workspace_root(self, root: impl Into<PathBuf>) -> Self {
        self.shared.set_workspace_root(root.into());
        self
    }

    pub fn with_mcp_apps_enabled(self, enabled: bool) -> Self {
        self.shared.set_mcp_apps_enabled(enabled);
        self
    }

    pub fn with_runtime_descriptor(self, descriptor: LoopbackRuntimeDescriptor) -> Self {
        self.shared.set_runtime_descriptor(descriptor);
        self
    }

    pub fn with_workspace_policy(
        self,
        policy: Option<&WorkspacePolicySpec>,
    ) -> Result<Self, ApplicationError> {
        self.shared.apply_workspace_policy(policy)?;
        Ok(self)
    }

    pub fn with_trusted_waiver_loader(self, loader: TrustedWaiverLoaderFn) -> Self {
        self.shared.set_trusted_waiver_loader(loader);
        self
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        self.shared.set_read_only(read_only);
    }

    pub fn set_toolsets(&mut self, enabled: BTreeSet<ToolToolset>) {
        self.shared.set_toolsets(enabled);
    }

    pub fn set_tool_profile(&mut self, profile: ToolProfile) {
        self.shared.set_tool_profile(profile);
    }

    pub fn refresh_workspace_policy(&self) -> bool {
        refresh_workspace_policy_logged(&self.shared)
    }

    pub fn lifecycle_state(&self) -> SessionLifecycleState {
        self.shared.lifecycle_state()
    }

    pub fn is_shutdown(&self) -> bool {
        self.lifecycle_state() == SessionLifecycleState::Closing
    }

    pub fn active_subscriber_count(&self) -> usize {
        self.shared.active_subscriber_count()
    }

    pub fn is_watcher_running(&self) -> bool {
        self.shared.is_watcher_running()
    }

    pub fn subscriptions(&self) -> &crate::subscriptions::McpSubscriptionHub {
        self.shared.subscriptions()
    }

    pub fn actor(&self) -> ApprovalActor {
        ApprovalActor::McpAgent {
            client: self.shared.client_name(),
        }
    }

    pub(crate) fn resolve_runtime_handle(
        &mut self,
    ) -> Result<tokio::runtime::Handle, ToolExecError> {
        if let Some(ref handle) = self.rt_handle {
            return Ok(handle.clone());
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            return Ok(handle);
        }
        if self.fallback_rt.is_none() {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .map_err(|e| {
                    ToolExecError::internal(
                        "RUNTIME_INIT_FAILED",
                        format!("failed initializing MCP Tokio runtime: {e}"),
                    )
                })?;
            self.fallback_rt = Some(rt);
        }
        self.fallback_rt
            .as_ref()
            .map(|rt| rt.handle().clone())
            .ok_or_else(|| {
                ToolExecError::internal("RUNTIME_UNAVAILABLE", "MCP Tokio runtime unavailable")
            })
    }

    /// Cancels an active or queued JSON-RPC request by its `requestId` value.
    pub fn cancel_request(&mut self, request_id: &Value) {
        self.shared.cancel_request(request_id);
    }
}
