//! Sticky workspace policy guard, session control state, waiver resolution, and audit gate (`S4-2`).
//!
//! Delegates policy intersection and sticky tamper/deletion tracking to `WorkspacePolicyService`
//! and `ToolCatalogView` while keeping locks strictly short-lived and decoupled from async/I/O.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use p2a_application::{
    AppServices, ApplicationError, EffectiveMcpPolicy, LoopbackRuntimeDescriptor, ToolCatalogView,
    WorkspacePolicyService, WorkspacePolicySpec, WORKSPACE_POLICY_REL_PATH,
};

use super::policy_cache::{
    antigravity_ui_active_for_era_state, apply_initial_policy_load, build_policy_request,
    clone_scratch_control_state, diagnostics_from_cache, mcp_apps_active_for_era_state,
    mcp_apps_active_for_params_state, refresh_sticky_cache_state, PolicyCacheState,
    PolicyControlSnapshot, PolicyDiagnosticsSnapshot, PolicyRefreshOutcome, StickyPolicyTargets,
    UiExtensionQuery,
};
use super::policy_loader::TrustedWaiverLoaderFn;

use crate::era::{
    McpLogLevel, McpSessionConfig, ProtocolEra, SessionControlState, SessionLifecycleState,
};
use crate::tools::{shared_policy_tool_catalog, ToolProfile, ToolToolset};

/// Cohesive configuration updates applied via [`McpPolicyGuard::configure`].
pub(crate) enum PolicyConfigUpdate {
    WorkspaceRoot(PathBuf),
    RuntimeDescriptor(LoopbackRuntimeDescriptor),
    TrustedWaiverLoader(TrustedWaiverLoaderFn),
    McpAppsEnabled(bool),
    ReadOnly(bool),
    Toolsets(BTreeSet<ToolToolset>),
    ToolProfile(ToolProfile),
    WorkspacePolicy(Option<WorkspacePolicySpec>),
    MarkLifecycleReady,
}

#[derive(Default)]
pub(super) struct PolicyWorkspaceEnv {
    workspace_root: Option<PathBuf>,
    runtime_descriptor_override: Option<LoopbackRuntimeDescriptor>,
    trusted_waiver_loader: Option<TrustedWaiverLoaderFn>,
}

impl PolicyWorkspaceEnv {
    pub(super) fn set_workspace_root(&mut self, root: PathBuf) {
        self.workspace_root = Some(root);
    }

    pub(super) fn set_runtime_descriptor(&mut self, descriptor: LoopbackRuntimeDescriptor) {
        self.runtime_descriptor_override = Some(descriptor);
    }

    pub(super) fn set_trusted_waiver_loader(&mut self, loader: TrustedWaiverLoaderFn) {
        self.trusted_waiver_loader = Some(loader);
    }

    pub(super) fn workspace_root(&self) -> Option<PathBuf> {
        self.workspace_root.clone()
    }

    pub(super) fn has_workspace_root(&self) -> bool {
        self.workspace_root.is_some()
    }

    pub(super) fn handoff_inputs(&self) -> (Option<PathBuf>, Option<LoopbackRuntimeDescriptor>) {
        (
            self.workspace_root.clone(),
            self.runtime_descriptor_override.clone(),
        )
    }

    pub(super) fn trusted_waiver_loader(&self) -> Option<TrustedWaiverLoaderFn> {
        self.trusted_waiver_loader.clone()
    }
}

/// Cohesive workspace policy, session control, waiver, and replay-token guard (`S4-2`).
pub struct McpPolicyGuard {
    services: Arc<AppServices>,
    policy_service: WorkspacePolicyService,
    tool_catalog: &'static ToolCatalogView,
    control: Mutex<SessionControlState>,
    policy_cache: Mutex<PolicyCacheState>,
    workspace_env: Arc<Mutex<PolicyWorkspaceEnv>>,
    consumed_token_ids: Mutex<BTreeSet<String>>,
}

impl std::fmt::Debug for McpPolicyGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let snap = self.snapshot();
        f.debug_struct("McpPolicyGuard")
            .field("lifecycle", &snap.lifecycle)
            .field("diagnostics", &snap.diagnostics)
            .finish()
    }
}

impl McpPolicyGuard {
    pub(super) fn new(
        services: Arc<AppServices>,
        workspace_env: Arc<Mutex<PolicyWorkspaceEnv>>,
        config: McpSessionConfig,
    ) -> Self {
        let policy_service = WorkspacePolicyService::new();
        let tool_catalog = shared_policy_tool_catalog();
        let req = build_policy_request(
            config.read_only,
            config.tool_profile,
            &config.enabled_toolsets,
        );
        let effective_policy = policy_service
            .evaluate_tools(&req, None, tool_catalog)
            .unwrap_or_else(|_| super::policy_loader::fail_closed_empty_policy());
        Self {
            services,
            policy_service,
            tool_catalog,
            control: Mutex::new(SessionControlState {
                lifecycle: SessionLifecycleState::Uninitialized,
                negotiated_initialize_era: ProtocolEra::Legacy20250326,
                discovery_seen: false,
                startup_read_only: config.read_only,
                read_only: effective_policy.read_only,
                enabled_toolsets: config.enabled_toolsets,
                tool_profile: config.tool_profile,
                client_name: "unknown".to_string(),
                min_log_level: McpLogLevel::Info,
                workspace_policy: None,
                effective_policy,
                mcp_apps_enabled: false,
                client_supports_mcp_apps: false,
                client_supports_antigravity_ui: false,
            }),
            policy_cache: Mutex::new(PolicyCacheState::default()),
            workspace_env,
            consumed_token_ids: Mutex::new(BTreeSet::new()),
        }
    }

    pub(super) fn configure(&self, update: PolicyConfigUpdate) -> Result<(), ApplicationError> {
        match update {
            PolicyConfigUpdate::WorkspaceRoot(root) => self.set_workspace_root(root),
            PolicyConfigUpdate::RuntimeDescriptor(descriptor) => {
                self.set_runtime_descriptor(descriptor)
            }
            PolicyConfigUpdate::TrustedWaiverLoader(loader) => {
                self.set_trusted_waiver_loader(loader)
            }
            PolicyConfigUpdate::McpAppsEnabled(enabled) => self.set_mcp_apps_enabled(enabled),
            PolicyConfigUpdate::ReadOnly(read_only) => self.set_read_only(read_only),
            PolicyConfigUpdate::Toolsets(enabled) => self.set_toolsets(enabled),
            PolicyConfigUpdate::ToolProfile(profile) => self.set_tool_profile(profile),
            PolicyConfigUpdate::WorkspacePolicy(policy) => {
                return self.apply_workspace_policy(policy.as_ref());
            }
            PolicyConfigUpdate::MarkLifecycleReady => self.set_lifecycle_ready_if_initializing(),
        }
        Ok(())
    }

    pub(super) fn snapshot(&self) -> PolicyControlSnapshot {
        let effective_policy = self.effective_policy();
        let (lifecycle, client_name, min_log_level) = self
            .control
            .lock()
            .map(|c| (c.lifecycle, c.client_name.clone(), c.min_log_level))
            .unwrap_or((
                SessionLifecycleState::Closing,
                "unknown".to_string(),
                McpLogLevel::Info,
            ));
        PolicyControlSnapshot {
            effective_policy,
            diagnostics: self.policy_diagnostics(),
            lifecycle,
            client_name,
            min_log_level: Some(min_log_level),
            tool_catalog: self.tool_catalog,
        }
    }

    pub(super) fn effective_policy(&self) -> EffectiveMcpPolicy {
        self.control
            .lock()
            .map(|c| c.effective_policy.clone())
            .unwrap_or_else(|_| super::policy_loader::fail_closed_empty_policy())
    }

    pub(super) fn with_control_mut<R>(
        &self,
        f: impl FnOnce(&mut SessionControlState) -> R,
    ) -> Option<R> {
        self.control.lock().ok().map(|mut ctrl| f(&mut ctrl))
    }

    fn set_lifecycle_ready_if_initializing(&self) {
        if let Ok(mut ctrl) = self.control.lock() {
            if ctrl.lifecycle == SessionLifecycleState::Initializing {
                ctrl.lifecycle = SessionLifecycleState::Ready;
            }
        }
    }

    fn set_workspace_root(&self, root: PathBuf) {
        if let Ok(mut env) = self.workspace_env.lock() {
            env.set_workspace_root(root);
        }
    }

    fn set_runtime_descriptor(&self, descriptor: LoopbackRuntimeDescriptor) {
        if let Ok(mut env) = self.workspace_env.lock() {
            env.set_runtime_descriptor(descriptor);
        }
    }

    fn set_trusted_waiver_loader(&self, loader: TrustedWaiverLoaderFn) {
        if let Ok(mut env) = self.workspace_env.lock() {
            env.set_trusted_waiver_loader(loader);
        }
    }

    fn set_mcp_apps_enabled(&self, enabled: bool) {
        if let Ok(mut ctrl) = self.control.lock() {
            ctrl.mcp_apps_enabled = enabled;
        }
    }

    fn set_read_only(&self, read_only: bool) {
        if let Ok(mut ctrl) = self.control.lock() {
            ctrl.startup_read_only = read_only;
            ctrl.read_only = read_only;
            self.recompute_control_policy(&mut ctrl);
        }
    }

    fn set_toolsets(&self, enabled: BTreeSet<ToolToolset>) {
        if let Ok(mut ctrl) = self.control.lock() {
            ctrl.enabled_toolsets = enabled;
            self.recompute_control_policy(&mut ctrl);
        }
    }

    fn set_tool_profile(&self, profile: ToolProfile) {
        if let Ok(mut ctrl) = self.control.lock() {
            ctrl.tool_profile = profile;
            self.recompute_control_policy(&mut ctrl);
        }
    }

    fn recompute_control_policy(&self, ctrl: &mut SessionControlState) {
        let req = build_policy_request(
            ctrl.startup_read_only,
            ctrl.tool_profile,
            &ctrl.enabled_toolsets,
        );
        ctrl.effective_policy = self
            .policy_service
            .evaluate_tools(&req, ctrl.workspace_policy.as_ref(), self.tool_catalog)
            .unwrap_or_else(|_| super::policy_loader::fail_closed_empty_policy());
        ctrl.read_only = ctrl.effective_policy.read_only;
    }

    fn apply_workspace_policy(
        &self,
        policy: Option<&WorkspacePolicySpec>,
    ) -> Result<(), ApplicationError> {
        {
            let mut ctrl = self
                .control
                .lock()
                .map_err(|_| ApplicationError::InvalidInput {
                    code: "LOCK_ERROR",
                    message: "failed locking MCP session control state".to_string(),
                })?;
            let req = build_policy_request(
                ctrl.startup_read_only,
                ctrl.tool_profile,
                &ctrl.enabled_toolsets,
            );
            let eff = self
                .policy_service
                .evaluate_tools(&req, policy, self.tool_catalog)?;
            ctrl.workspace_policy = policy.cloned();
            ctrl.effective_policy = eff;
            ctrl.read_only = ctrl.effective_policy.read_only;
        }
        let ws = self
            .workspace_env
            .lock()
            .ok()
            .and_then(|env| env.workspace_root());
        let has_disk_file = ws
            .as_deref()
            .is_some_and(|r| r.join(WORKSPACE_POLICY_REL_PATH).is_file());
        self.record_initial_policy_load(ws.as_deref(), policy.is_some() && has_disk_file, None);
        Ok(())
    }

    fn current_policy_request(&self) -> Option<p2a_application::McpPolicyRequest> {
        self.control
            .lock()
            .ok()
            .map(|c| build_policy_request(c.startup_read_only, c.tool_profile, &c.enabled_toolsets))
    }

    fn sticky_targets(&self) -> StickyPolicyTargets<'_> {
        StickyPolicyTargets {
            services: &self.services,
            tool_catalog: self.tool_catalog,
            control: &self.control,
            policy_cache: &self.policy_cache,
        }
    }

    fn record_initial_policy_load(
        &self,
        workspace_root: Option<&Path>,
        loaded_from_disk: bool,
        failed_code: Option<&'static str>,
    ) {
        let req = self.current_policy_request();
        apply_initial_policy_load(
            self.sticky_targets(),
            req,
            workspace_root,
            loaded_from_disk,
            failed_code,
        );
    }

    fn policy_diagnostics(&self) -> PolicyDiagnosticsSnapshot {
        self.policy_cache
            .lock()
            .map(|c| diagnostics_from_cache(&c))
            .unwrap_or(PolicyDiagnosticsSnapshot {
                policy_status: "failed_closed",
                failure_code: Some("POLICY_LOCK_ERROR"),
                failed_closed: true,
                ever_loaded_disk_policy: true,
            })
    }

    /// Refreshes `.prompt2aws/mcp-policy.yaml` fail-closed via `WorkspacePolicyFacade` /
    /// `WorkspacePolicyService`, returning whether effective visibility changed.
    pub(super) fn refresh_policy_state(&self) -> PolicyRefreshOutcome {
        let has_ws = self
            .workspace_env
            .lock()
            .ok()
            .is_some_and(|env| env.has_workspace_root());
        let visibility_changed = if has_ws {
            self.current_policy_request()
                .and_then(|req| refresh_sticky_cache_state(self.sticky_targets(), &req))
                .unwrap_or(false)
        } else {
            false
        };
        PolicyRefreshOutcome {
            visibility_changed,
            diagnostics: self.policy_diagnostics(),
        }
    }

    /// Combines replay-token inspection and marking in one narrow operation.
    pub(super) fn token_replay(&self, token_id: &str, mark: bool) -> bool {
        if let Ok(mut set) = self.consumed_token_ids.lock() {
            if mark {
                set.insert(token_id.to_string());
                false
            } else {
                set.contains(token_id)
            }
        } else {
            false
        }
    }

    pub(super) fn ui_extension_active(&self, query: UiExtensionQuery<'_>) -> bool {
        self.control.lock().is_ok_and(|c| match query {
            UiExtensionQuery::McpAppsForEra {
                era,
                params,
                legacy_override,
            } => mcp_apps_active_for_era_state(&c, era, params, legacy_override),
            UiExtensionQuery::McpAppsForParams {
                params,
                legacy_override,
            } => mcp_apps_active_for_params_state(&c, params, legacy_override),
            UiExtensionQuery::AntigravityUiForEra { era, params } => {
                antigravity_ui_active_for_era_state(&c, era, params)
            }
        })
    }

    pub(super) fn clone_scratch_control(&self, client_name: &str) -> Option<SessionControlState> {
        self.control
            .lock()
            .ok()
            .map(|c| clone_scratch_control_state(&c, client_name))
    }
}
