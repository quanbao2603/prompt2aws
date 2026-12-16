//! Per-session handle (`McpSession`) and thin per-request execution snapshot (`McpExecutionContext`).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use p2a_application::{
    AppServices, ApplicationError, EffectiveMcpPolicy, LoopbackRuntimeDescriptor,
    WorkspacePolicySpec,
};
use p2a_ports::ApprovalActor;
use serde_json::Value;

use crate::protocol::http_session_store::HttpSessionStore;
use crate::protocol::policy_guard::McpPolicyGuard;
use crate::protocol::progress_tracker::McpProgressTracker;
use crate::protocol::subscriptions::{McpSubscriptionHub, SubscriptionManager};
use crate::protocol::waivers::TrustedWaiverLoaderFn;
use crate::protocol::{
    ExportWriteFn, McpEntropyHandle, McpSessionConfig, McpSharedState, ProtocolEra,
    SessionLifecycleState, ToolExecError, ToolProfile, ToolToolset, DEFAULT_MAX_ACTIVE,
};

/// Thin per-request execution snapshot passed to async and `spawn_blocking` workers (`S4-2`).
#[derive(Clone, Debug)]
pub struct McpExecutionContext {
    pub(crate) shared: Arc<McpSharedState>,
    pub(crate) actor: ApprovalActor,
    pub(crate) legacy_mcp_apps_override: Option<bool>,
}

impl McpExecutionContext {
    pub fn actor(&self) -> &ApprovalActor {
        &self.actor
    }

    pub fn services(&self) -> &Arc<AppServices> {
        self.shared.services()
    }

    pub fn progress(&self) -> &Arc<McpProgressTracker> {
        self.shared.progress()
    }

    pub fn subscriptions(&self) -> &Arc<McpSubscriptionHub> {
        self.shared.subscriptions()
    }

    pub fn policy(&self) -> &Arc<McpPolicyGuard> {
        self.shared.policy()
    }

    pub fn sessions(&self) -> &Arc<HttpSessionStore> {
        self.shared.sessions()
    }

    pub fn export_writer(&self) -> &ExportWriteFn {
        self.shared.export_writer()
    }

    pub(crate) fn nonce_source(&self) -> &McpEntropyHandle {
        self.shared.nonce_source()
    }

    pub(crate) fn effective_policy(&self) -> EffectiveMcpPolicy {
        self.shared.policy().effective_policy()
    }

    pub(crate) fn mcp_apps_active_for_era(&self, era: ProtocolEra, params: &Value) -> bool {
        self.shared
            .policy()
            .mcp_apps_active_for_era(era, params, self.legacy_mcp_apps_override)
    }

    pub(crate) fn mcp_apps_active_for_params(&self, params: &Value) -> bool {
        self.shared
            .policy()
            .mcp_apps_active_for_params(params, self.legacy_mcp_apps_override)
    }

    pub(crate) fn antigravity_ui_active_for_era(&self, era: ProtocolEra, params: &Value) -> bool {
        self.shared
            .policy()
            .antigravity_ui_active_for_era(era, params)
    }
}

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
        Self::with_config_and_http_concurrency(
            services,
            export_writer,
            rt_handle,
            config,
            DEFAULT_MAX_ACTIVE,
        )
    }

    pub(crate) fn with_config_and_http_concurrency(
        services: Arc<AppServices>,
        export_writer: ExportWriteFn,
        rt_handle: Option<tokio::runtime::Handle>,
        config: McpSessionConfig,
        max_http_concurrent_requests: usize,
    ) -> Self {
        let shared = Arc::new(McpSharedState::new(
            services,
            export_writer,
            config,
            max_http_concurrent_requests,
        ));
        Self {
            shared,
            rt_handle,
            fallback_rt: None,
        }
    }

    pub fn shared_state(&self) -> Arc<McpSharedState> {
        Arc::clone(&self.shared)
    }

    pub fn subscriptions(&self) -> Arc<SubscriptionManager> {
        Arc::clone(self.shared.subscriptions())
    }

    pub fn effective_policy(&self) -> EffectiveMcpPolicy {
        self.shared.policy().effective_policy()
    }

    /// Binds workspace root for `.prompt2aws/server-runtime.json` handoffs and hot-reloaded
    /// workspace policy + waiver snapshot resolution (`M-P1-3`).
    pub fn with_workspace_root(self, root: impl Into<PathBuf>) -> Self {
        self.shared.policy().set_workspace_root(root.into());
        self
    }

    /// Opts in (or keeps disabled) MCP Apps (`io.modelcontextprotocol/ui`) advertisement (`M3-4`).
    pub fn with_mcp_apps_enabled(self, enabled: bool) -> Self {
        self.shared.policy().set_mcp_apps_enabled(enabled);
        self
    }

    /// Sets an in-memory loopback server runtime descriptor override (for `M3-3` embedded HTTP bridge).
    pub fn with_runtime_descriptor(self, descriptor: LoopbackRuntimeDescriptor) -> Self {
        self.shared.policy().set_runtime_descriptor(descriptor);
        self
    }

    /// Intersects startup flags with optional `.prompt2aws/mcp-policy.yaml`, failing closed on empty intersection.
    pub fn with_workspace_policy(
        self,
        policy: Option<&WorkspacePolicySpec>,
    ) -> Result<Self, ApplicationError> {
        self.shared.policy().apply_workspace_policy(policy)?;
        Ok(self)
    }

    /// Attaches a workspace-confined read-only trusted waiver loader (`M1-3`).
    pub fn with_trusted_waiver_loader(self, loader: TrustedWaiverLoaderFn) -> Self {
        self.shared.policy().set_trusted_waiver_loader(loader);
        self
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        self.shared.policy().set_read_only(read_only);
    }

    pub fn set_toolsets(&mut self, enabled: BTreeSet<ToolToolset>) {
        self.shared.policy().set_toolsets(enabled);
    }

    pub fn set_tool_profile(&mut self, profile: ToolProfile) {
        self.shared.policy().set_tool_profile(profile);
    }

    pub fn lifecycle_state(&self) -> SessionLifecycleState {
        self.shared.policy().lifecycle_state()
    }

    pub fn is_shutdown(&self) -> bool {
        self.lifecycle_state() == SessionLifecycleState::Closing
    }

    pub fn actor(&self) -> ApprovalActor {
        ApprovalActor::McpAgent {
            client: self.shared.policy().client_name(),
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
