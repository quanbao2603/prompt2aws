//! Sticky workspace policy guard, session control state, waiver resolution, and audit gate (`S4-2`).
//!
//! Delegates policy intersection and sticky tamper/deletion tracking to `WorkspacePolicyService`
//! and `ToolCatalogView` while keeping locks strictly short-lived and decoupled from async/I/O.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use p2a_application::{
    AppServices, ApplicationError, EffectiveMcpPolicy, LoopbackRuntimeDescriptor, McpPolicyRequest,
    PolicyWaiver, ToolCatalogView, WorkspacePolicyService, WorkspacePolicySpec,
    WORKSPACE_POLICY_REL_PATH,
};
use p2a_ports::{ApprovalActor, AuditEventRecord};
use serde_json::Value;

use crate::protocol::budget::whitelist_audit_details;
use crate::protocol::logging::McpLogLevel;
use crate::protocol::policy_cache::{
    antigravity_ui_active_for_era_state, apply_initial_policy_load, build_policy_request,
    clone_scratch_control_state, diagnostics_from_cache, mcp_apps_active_for_era_state,
    mcp_apps_active_for_params_state, refresh_sticky_cache_state, PolicyCacheState,
    PolicyDiagnosticsSnapshot, PolicyRefreshOutcome, StickyPolicyTargets,
};
use crate::protocol::policy_loader;
use crate::protocol::rpc_framing::ToolExecError;
use crate::protocol::waivers::TrustedWaiverLoaderFn;
use crate::protocol::{
    McpSessionConfig, ProtocolEra, SessionControlState, SessionLifecycleState, ToolProfile,
    ToolToolset,
};
use crate::tools::shared_policy_tool_catalog;

#[derive(Default)]
struct PolicyWorkspaceEnv {
    workspace_root: Option<PathBuf>,
    runtime_descriptor_override: Option<LoopbackRuntimeDescriptor>,
    trusted_waiver_loader: Option<TrustedWaiverLoaderFn>,
}

/// Cohesive workspace policy, session control, waiver, and replay-token guard (`S4-2`).
pub struct McpPolicyGuard {
    services: Arc<AppServices>,
    policy_service: WorkspacePolicyService,
    tool_catalog: &'static ToolCatalogView,
    control: Mutex<SessionControlState>,
    policy_cache: Mutex<PolicyCacheState>,
    workspace_env: Mutex<PolicyWorkspaceEnv>,
    consumed_token_ids: Mutex<BTreeSet<String>>,
}

impl std::fmt::Debug for McpPolicyGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpPolicyGuard")
            .field("lifecycle", &self.lifecycle_state())
            .field("diagnostics", &self.policy_diagnostics())
            .finish()
    }
}

impl McpPolicyGuard {
    pub(crate) fn new(services: Arc<AppServices>, config: McpSessionConfig) -> Self {
        let policy_service = WorkspacePolicyService::new();
        let tool_catalog = shared_policy_tool_catalog();
        let req = build_policy_request(
            config.read_only,
            config.tool_profile,
            &config.enabled_toolsets,
        );
        let effective_policy = policy_service
            .evaluate_tools(&req, None, tool_catalog)
            .unwrap_or_else(|_| policy_loader::fail_closed_empty_policy());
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
            workspace_env: Mutex::new(PolicyWorkspaceEnv::default()),
            consumed_token_ids: Mutex::new(BTreeSet::new()),
        }
    }

    pub fn tool_catalog(&self) -> &'static ToolCatalogView {
        self.tool_catalog
    }

    pub fn effective_policy(&self) -> EffectiveMcpPolicy {
        self.control
            .lock()
            .map(|c| c.effective_policy.clone())
            .unwrap_or_else(|_| policy_loader::fail_closed_empty_policy())
    }

    pub fn lifecycle_state(&self) -> SessionLifecycleState {
        self.control
            .lock()
            .map(|c| c.lifecycle)
            .unwrap_or(SessionLifecycleState::Closing)
    }

    pub(crate) fn client_name(&self) -> String {
        self.control
            .lock()
            .map(|c| c.client_name.clone())
            .unwrap_or_else(|_| "unknown".to_string())
    }

    pub(crate) fn min_log_level(&self) -> Option<McpLogLevel> {
        self.control.lock().ok().map(|c| c.min_log_level)
    }

    pub(crate) fn with_control_mut<R>(
        &self,
        f: impl FnOnce(&mut SessionControlState) -> R,
    ) -> Option<R> {
        self.control.lock().ok().map(|mut ctrl| f(&mut ctrl))
    }

    pub(crate) fn set_lifecycle_ready_if_initializing(&self) {
        if let Ok(mut ctrl) = self.control.lock() {
            if ctrl.lifecycle == SessionLifecycleState::Initializing {
                ctrl.lifecycle = SessionLifecycleState::Ready;
            }
        }
    }

    pub(crate) fn set_workspace_root(&self, root: PathBuf) {
        if let Ok(mut env) = self.workspace_env.lock() {
            env.workspace_root = Some(root);
        }
    }

    pub(crate) fn set_runtime_descriptor(&self, descriptor: LoopbackRuntimeDescriptor) {
        if let Ok(mut env) = self.workspace_env.lock() {
            env.runtime_descriptor_override = Some(descriptor);
        }
    }

    pub(crate) fn set_trusted_waiver_loader(&self, loader: TrustedWaiverLoaderFn) {
        if let Ok(mut env) = self.workspace_env.lock() {
            env.trusted_waiver_loader = Some(loader);
        }
    }

    pub(crate) fn set_mcp_apps_enabled(&self, enabled: bool) {
        if let Ok(mut ctrl) = self.control.lock() {
            ctrl.mcp_apps_enabled = enabled;
        }
    }

    pub(crate) fn set_read_only(&self, read_only: bool) {
        if let Ok(mut ctrl) = self.control.lock() {
            ctrl.startup_read_only = read_only;
            ctrl.read_only = read_only;
            self.recompute_control_policy(&mut ctrl);
        }
    }

    pub(crate) fn set_toolsets(&self, enabled: BTreeSet<ToolToolset>) {
        if let Ok(mut ctrl) = self.control.lock() {
            ctrl.enabled_toolsets = enabled;
            self.recompute_control_policy(&mut ctrl);
        }
    }

    pub(crate) fn set_tool_profile(&self, profile: ToolProfile) {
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
            .unwrap_or_else(|_| policy_loader::fail_closed_empty_policy());
        ctrl.read_only = ctrl.effective_policy.read_only;
    }

    pub(crate) fn apply_workspace_policy(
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
            .and_then(|env| env.workspace_root.clone());
        let has_disk_file = ws
            .as_deref()
            .is_some_and(|r| r.join(WORKSPACE_POLICY_REL_PATH).is_file());
        self.record_initial_policy_load(ws.as_deref(), policy.is_some() && has_disk_file, None);
        Ok(())
    }

    fn current_policy_request(&self) -> Option<McpPolicyRequest> {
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

    pub(crate) fn record_initial_policy_load(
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

    pub(crate) fn policy_diagnostics(&self) -> PolicyDiagnosticsSnapshot {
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
    pub(crate) fn refresh_policy_state(&self) -> PolicyRefreshOutcome {
        let has_ws = self
            .workspace_env
            .lock()
            .ok()
            .is_some_and(|env| env.workspace_root.is_some());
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

    pub(crate) fn is_token_consumed(&self, token_id: &str) -> bool {
        self.consumed_token_ids
            .lock()
            .map(|set| set.contains(token_id))
            .unwrap_or(false)
    }

    pub(crate) fn mark_token_consumed(&self, token_id: String) {
        if let Ok(mut set) = self.consumed_token_ids.lock() {
            set.insert(token_id);
        }
    }

    pub(crate) fn check_export_path(&self, rel_path: &str) -> Result<String, ToolExecError> {
        let policy = self.effective_policy();
        policy_loader::check_effective_export_path(&policy, rel_path)
    }

    pub(crate) fn resolve_trusted_waivers(
        &self,
        doc_revision: u64,
        requested_ids: Option<&[String]>,
    ) -> Result<Vec<PolicyWaiver>, ToolExecError> {
        let loader = self
            .workspace_env
            .lock()
            .map_err(|_| ToolExecError::internal("LOCK_ERROR", "waiver loader lock failed"))?
            .trusted_waiver_loader
            .clone();
        if let Some(f) = loader {
            return f(doc_revision, requested_ids);
        }
        let outcome = self.refresh_policy_state();
        if outcome.diagnostics.failed_closed {
            return Err(ToolExecError::policy_denied(
                outcome
                    .diagnostics
                    .failure_code
                    .unwrap_or("POLICY_FAILED_CLOSED"),
                "workspace policy is currently fail-closed; waivers cannot be loaded",
            ));
        }
        self.services
            .governance_drift()
            .waivers()
            .select_configured_for_document(doc_revision, requested_ids, true, true)
            .map_err(ToolExecError::from_app_err)
    }

    pub(crate) fn build_review_handoff(&self, doc_id: Option<&str>, proposal_id: &str) -> Value {
        let (ws, desc) = self
            .workspace_env
            .lock()
            .ok()
            .map(|env| {
                (
                    env.workspace_root.clone(),
                    env.runtime_descriptor_override.clone(),
                )
            })
            .unwrap_or((None, None));
        policy_loader::build_review_handoff_value(
            &self.services,
            ws.as_deref(),
            desc.as_ref(),
            doc_id,
            proposal_id,
        )
    }

    pub(crate) fn audit(
        &self,
        actor: &ApprovalActor,
        doc_id: Option<&str>,
        action: &str,
        status: &str,
        details: Value,
        now: u64,
    ) -> Result<(), ToolExecError> {
        let safe_details = whitelist_audit_details(details);
        self.services
            .workspace_policy()
            .record_audit_event(doc_id, actor, action, status, safe_details, now)
            .map_err(|e| {
                ToolExecError::internal(
                    "AUDIT_FAILED",
                    format!("failed recording MCP audit event: {e}"),
                )
            })
    }

    pub(crate) fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ToolExecError> {
        self.services
            .workspace_policy()
            .list_audit_events(document_id, limit)
            .map_err(ToolExecError::from_app_err)
    }

    pub(crate) fn mcp_apps_active_for_era(
        &self,
        era: ProtocolEra,
        params: &Value,
        legacy_override: Option<bool>,
    ) -> bool {
        self.control
            .lock()
            .is_ok_and(|c| mcp_apps_active_for_era_state(&c, era, params, legacy_override))
    }

    pub(crate) fn mcp_apps_active_for_params(
        &self,
        params: &Value,
        legacy_override: Option<bool>,
    ) -> bool {
        self.control
            .lock()
            .is_ok_and(|c| mcp_apps_active_for_params_state(&c, params, legacy_override))
    }

    pub(crate) fn antigravity_ui_active_for_era(&self, era: ProtocolEra, params: &Value) -> bool {
        self.control
            .lock()
            .is_ok_and(|c| antigravity_ui_active_for_era_state(&c, era, params))
    }

    pub(crate) fn clone_scratch_control(&self, client_name: &str) -> Option<SessionControlState> {
        self.control
            .lock()
            .ok()
            .map(|c| clone_scratch_control_state(&c, client_name))
    }
}
