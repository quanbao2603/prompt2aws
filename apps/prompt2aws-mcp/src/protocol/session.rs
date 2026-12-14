//! Per-session handle (`McpSession`) and per-request execution snapshot (`McpExecutionContext`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use p2a_application::{
    AppServices, ApplicationError, EffectiveMcpPolicy, LoopbackRuntimeDescriptor, PolicyWaiver,
    WorkspacePolicySpec,
};
use p2a_ports::ApprovalActor;
use p2a_schema::ArchitectureDocument;
use serde_json::Value;

use crate::protocol::budget::whitelist_audit_details;
use crate::protocol::era::{MCP_MODERN_PROTOCOL_VERSION, META_PROTOCOL_VERSION_KEY};
use crate::protocol::policy_cache::PolicyCacheState;
use crate::protocol::subscriptions::SubscriptionManager;
use crate::protocol::waivers::TrustedWaiverLoaderFn;
use crate::protocol::{
    compute_effective_mcp_policy, logging, mcp_apps, policy_loader, ExportWriteFn,
    McpSessionConfig, McpSharedState, ProtocolEra, SessionControlState, SessionLifecycleState,
    ToolExecError, ToolProfile, ToolToolset,
};

/// Lock-free per-request execution snapshot passed to async and `spawn_blocking` workers.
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

    pub(crate) fn open_document_or_not_found(
        &self,
        document_id: &str,
    ) -> Result<ArchitectureDocument, ToolExecError> {
        self.shared
            .services
            .workspace()
            .open_document(document_id)
            .map_err(ToolExecError::from_app_err)?
            .ok_or_else(|| {
                ToolExecError::not_found(
                    "DOC_NOT_FOUND",
                    format!("document '{document_id}' not found"),
                )
            })
    }

    pub(crate) fn audit(
        &self,
        doc_id: Option<&str>,
        action: &str,
        status: &str,
        details: Value,
        now: u64,
    ) -> Result<(), ToolExecError> {
        let safe_details = whitelist_audit_details(details);
        self.shared
            .services
            .record_audit_event(doc_id, &self.actor, action, status, safe_details, now)
            .map_err(|e| {
                ToolExecError::internal(
                    "AUDIT_FAILED",
                    format!("failed recording MCP audit event: {e}"),
                )
            })
    }

    pub(crate) fn is_token_consumed(&self, token_id: &str) -> bool {
        self.shared
            .consumed_token_ids
            .lock()
            .map(|set| set.contains(token_id))
            .unwrap_or(false)
    }

    pub(crate) fn mark_token_consumed(&self, token_id: String) {
        if let Ok(mut set) = self.shared.consumed_token_ids.lock() {
            set.insert(token_id);
        }
    }

    pub(crate) fn resolve_trusted_waivers(
        &self,
        doc_revision: u64,
        requested_ids: Option<&[String]>,
    ) -> Result<Vec<PolicyWaiver>, ToolExecError> {
        crate::protocol::waivers::resolve_trusted_waivers_for_ctx(self, doc_revision, requested_ids)
    }

    pub(crate) fn effective_policy(&self) -> EffectiveMcpPolicy {
        self.shared
            .control
            .lock()
            .map(|c| c.effective_policy.clone())
            .unwrap_or_else(|_| policy_loader::fail_closed_empty_policy())
    }

    pub(crate) fn check_export_path(&self, rel_path: &str) -> Result<String, ToolExecError> {
        let policy = self.effective_policy();
        policy_loader::check_effective_export_path(&policy, rel_path)
    }

    pub(crate) fn build_review_handoff(&self, doc_id: Option<&str>, proposal_id: &str) -> Value {
        let ws = self
            .shared
            .workspace_root
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let desc = self
            .shared
            .runtime_descriptor_override
            .lock()
            .ok()
            .and_then(|g| g.clone());
        policy_loader::build_review_handoff_value(ws.as_deref(), desc.as_ref(), doc_id, proposal_id)
    }

    pub(crate) fn mcp_apps_active_for_era(&self, era: ProtocolEra, params: &Value) -> bool {
        let Ok(ctrl) = self.shared.control.lock() else {
            return false;
        };
        if !ctrl.mcp_apps_enabled {
            return false;
        }
        match era {
            ProtocolEra::Modern20260728 => {
                mcp_apps::client_advertises_mcp_apps_for_era(era, params)
            }
            ProtocolEra::Legacy20250326 | ProtocolEra::Initialize20250618 => {
                if let Some(overridden) = self.legacy_mcp_apps_override {
                    overridden
                } else {
                    ctrl.lifecycle == SessionLifecycleState::Ready && ctrl.client_supports_mcp_apps
                }
            }
        }
    }

    pub(crate) fn mcp_apps_active_for_params(&self, params: &Value) -> bool {
        let is_modern = params
            .get("_meta")
            .and_then(|m| m.get(META_PROTOCOL_VERSION_KEY))
            .and_then(Value::as_str)
            == Some(MCP_MODERN_PROTOCOL_VERSION);
        let era = if is_modern {
            ProtocolEra::Modern20260728
        } else if self.legacy_mcp_apps_override.is_some() {
            ProtocolEra::Initialize20250618
        } else {
            self.shared
                .control
                .lock()
                .map(|c| c.negotiated_initialize_era)
                .unwrap_or(ProtocolEra::Legacy20250326)
        };
        self.mcp_apps_active_for_era(era, params)
    }

    pub(crate) fn antigravity_ui_active_for_era(&self, era: ProtocolEra, params: &Value) -> bool {
        let Ok(ctrl) = self.shared.control.lock() else {
            return false;
        };
        if !ctrl.mcp_apps_enabled {
            return false;
        }
        match era {
            ProtocolEra::Modern20260728 => {
                mcp_apps::client_advertises_antigravity_ui_for_era(era, params)
            }
            ProtocolEra::Legacy20250326 | ProtocolEra::Initialize20250618 => {
                ctrl.lifecycle == SessionLifecycleState::Ready
                    && ctrl.client_supports_antigravity_ui
            }
        }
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
        let effective_policy = policy_loader::compute_effective_mcp_policy_or_fail_closed(
            config.read_only,
            config.tool_profile,
            &config.enabled_toolsets,
            None,
        );
        let shared = Arc::new(McpSharedState {
            services,
            export_writer,
            trusted_waiver_loader: Mutex::new(None),
            workspace_root: Mutex::new(None),
            runtime_descriptor_override: Mutex::new(None),
            control: Mutex::new(SessionControlState {
                lifecycle: SessionLifecycleState::Uninitialized,
                negotiated_initialize_era: ProtocolEra::Legacy20250326,
                discovery_seen: false,
                startup_read_only: config.read_only,
                read_only: effective_policy.read_only,
                enabled_toolsets: config.enabled_toolsets,
                tool_profile: config.tool_profile,
                client_name: "unknown".to_string(),
                min_log_level: logging::McpLogLevel::Info,
                workspace_policy: None,
                effective_policy,
                mcp_apps_enabled: false,
                client_supports_mcp_apps: false,
                client_supports_antigravity_ui: false,
            }),
            policy_cache: Mutex::new(PolicyCacheState::default()),
            cancelled_request_ids: Mutex::new(BTreeSet::new()),
            cancelled_order: Mutex::new(VecDeque::new()),
            active_cancellations: Mutex::new(BTreeMap::new()),
            consumed_token_ids: Mutex::new(BTreeSet::new()),
            preview_semaphore: Arc::new(tokio::sync::Semaphore::new(
                crate::handlers::visual_preview::MAX_CONCURRENT_PREVIEW_RENDERS,
            )),
            subscriptions: Arc::new(SubscriptionManager::new()),
            stdio_notify_tx: Mutex::new(None),
        });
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
        Arc::clone(&self.shared.subscriptions)
    }

    pub fn effective_policy(&self) -> EffectiveMcpPolicy {
        self.shared
            .control
            .lock()
            .map(|c| c.effective_policy.clone())
            .unwrap_or_else(|_| policy_loader::fail_closed_empty_policy())
    }

    /// Binds workspace root for `.prompt2aws/server-runtime.json` handoffs and hot-reloaded
    /// workspace policy + waiver snapshot resolution (`M-P1-3`).
    pub fn with_workspace_root(self, root: impl Into<PathBuf>) -> Self {
        let root_path = root.into();
        if let Ok(mut guard) = self.shared.workspace_root.lock() {
            *guard = Some(root_path);
        }
        self
    }

    /// Opts in (or keeps disabled) MCP Apps (`io.modelcontextprotocol/ui`) advertisement (`M3-4`).
    pub fn with_mcp_apps_enabled(self, enabled: bool) -> Self {
        if let Ok(mut ctrl) = self.shared.control.lock() {
            ctrl.mcp_apps_enabled = enabled;
        }
        self
    }

    /// Sets an in-memory loopback server runtime descriptor override (for `M3-3` embedded HTTP bridge).
    pub fn with_runtime_descriptor(self, descriptor: LoopbackRuntimeDescriptor) -> Self {
        if let Ok(mut guard) = self.shared.runtime_descriptor_override.lock() {
            *guard = Some(descriptor);
        }
        self
    }

    /// Intersects startup flags with optional `.prompt2aws/mcp-policy.yaml`, failing closed on empty intersection.
    pub fn with_workspace_policy(
        self,
        policy: Option<&WorkspacePolicySpec>,
    ) -> Result<Self, ApplicationError> {
        let mut ctrl = self
            .shared
            .control
            .lock()
            .map_err(|_| ApplicationError::InvalidInput {
                code: "LOCK_ERROR",
                message: "failed locking MCP session control state".to_string(),
            })?;
        let eff = compute_effective_mcp_policy(
            ctrl.startup_read_only,
            ctrl.tool_profile,
            &ctrl.enabled_toolsets,
            policy,
        )?;
        ctrl.workspace_policy = policy.cloned();
        ctrl.effective_policy = eff;
        ctrl.read_only = ctrl.effective_policy.read_only;
        drop(ctrl);
        let ws = self
            .shared
            .workspace_root
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let has_disk_file = ws
            .as_deref()
            .is_some_and(|r| r.join(p2a_application::WORKSPACE_POLICY_REL_PATH).is_file());
        self.shared.record_initial_policy_load(
            ws.as_deref(),
            policy.is_some() && has_disk_file,
            None,
        );
        Ok(self)
    }

    /// Attaches a workspace-confined read-only trusted waiver loader (`M1-3`).
    pub fn with_trusted_waiver_loader(self, loader: TrustedWaiverLoaderFn) -> Self {
        if let Ok(mut guard) = self.shared.trusted_waiver_loader.lock() {
            *guard = Some(loader);
        }
        self
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        if let Ok(mut ctrl) = self.shared.control.lock() {
            ctrl.startup_read_only = read_only;
            ctrl.read_only = read_only;
            ctrl.recompute_effective_policy();
        }
    }

    pub fn set_toolsets(&mut self, enabled: BTreeSet<ToolToolset>) {
        if let Ok(mut ctrl) = self.shared.control.lock() {
            ctrl.enabled_toolsets = enabled;
            ctrl.recompute_effective_policy();
        }
    }

    pub fn set_tool_profile(&mut self, profile: ToolProfile) {
        if let Ok(mut ctrl) = self.shared.control.lock() {
            ctrl.tool_profile = profile;
            ctrl.recompute_effective_policy();
        }
    }

    pub fn lifecycle_state(&self) -> SessionLifecycleState {
        self.shared
            .control
            .lock()
            .map(|c| c.lifecycle)
            .unwrap_or(SessionLifecycleState::Closing)
    }

    pub fn is_shutdown(&self) -> bool {
        self.lifecycle_state() == SessionLifecycleState::Closing
    }

    pub fn actor(&self) -> ApprovalActor {
        let client = self
            .shared
            .control
            .lock()
            .map(|c| c.client_name.clone())
            .unwrap_or_else(|_| "unknown".to_string());
        ApprovalActor::McpAgent { client }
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
