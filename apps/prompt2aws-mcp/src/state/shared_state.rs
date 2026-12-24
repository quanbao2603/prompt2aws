//! Thin coordinator composing the MCP runtime subsystems: policy, progress, subscriptions, and nonce source (`S4-2`).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use p2a_application::{
    AiArchitectFacade, AppServices, ApplicationError, AuthModelFacade, CloudPricingFacade,
    DocumentCommands, DocumentQueries, EffectiveMcpPolicy, GovernanceDriftFacade,
    LoopbackRuntimeDescriptor, PageCommands, PolicyWaiver, ProposalWorkflowFacade,
    RenderExportFacade, ToolCatalogView, VersionHistoryFacade, WorkspacePolicySpec,
};
use p2a_ports::{ApprovalActor, AuditEventRecord};
use serde_json::Value;
use tokio::sync::{mpsc, OwnedSemaphorePermit};

pub use super::governance_gate::ExportWriteFn;
use super::governance_gate::McpGovernanceGate;
use super::policy_cache::{PolicyDiagnosticsSnapshot, PolicyRefreshOutcome, UiExtensionQuery};
use super::policy_guard::{McpPolicyGuard, PolicyConfigUpdate, PolicyWorkspaceEnv};
use super::policy_loader::TrustedWaiverLoaderFn;
use crate::era::{McpLogLevel, McpSessionConfig, SessionControlState, SessionLifecycleState};
use crate::progress::{McpCancelSignal, McpProgressTracker};
use crate::resource_policy::read_policy_resource_json;
use crate::rpc_framing::ToolExecError;
use crate::subscriptions::{
    McpSubscriptionHub, ModernListenSpec, SubscribableTarget, SubscriptionCoreGuard,
};
use crate::tools::{ToolProfile, ToolToolset};

/// Narrow CSPRNG nonce generator handle delegating to `AppServices::auth_model()`.
#[derive(Clone)]
pub(crate) struct McpEntropyHandle(Arc<AppServices>);

impl std::fmt::Debug for McpEntropyHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("McpEntropyHandle")
            .field(&"auth_model")
            .finish()
    }
}

impl McpEntropyHandle {
    pub(crate) fn new(services: Arc<AppServices>) -> Self {
        Self(services)
    }

    pub(crate) fn random_nonce_hex(&self) -> Result<String, ToolExecError> {
        self.0
            .auth_model()
            .random_nonce_hex()
            .map_err(ToolExecError::from_app_err)
    }
}

/// Thin coordinator composing the MCP runtime subsystems (`S4-2`).
pub struct McpSharedState {
    services: Arc<AppServices>,
    progress: Arc<McpProgressTracker>,
    subscriptions: Arc<McpSubscriptionHub>,
    policy_guard: Arc<McpPolicyGuard>,
    governance: McpGovernanceGate,
    nonce_source: McpEntropyHandle,
}

impl std::fmt::Debug for McpSharedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpSharedState")
            .field("services", &self.services)
            .field("progress", &self.progress)
            .field("subscriptions", &self.subscriptions)
            .field("policy_guard", &self.policy_guard)
            .finish()
    }
}

impl McpSharedState {
    pub(crate) fn new(
        services: Arc<AppServices>,
        export_writer: ExportWriteFn,
        config: McpSessionConfig,
    ) -> Self {
        let workspace_env = Arc::new(std::sync::Mutex::new(PolicyWorkspaceEnv::default()));
        let policy = Arc::new(McpPolicyGuard::new(
            Arc::clone(&services),
            Arc::clone(&workspace_env),
            config,
        ));
        let governance = McpGovernanceGate::new(
            Arc::clone(&services),
            Arc::clone(&policy),
            workspace_env,
            export_writer,
        );
        let nonce_source = McpEntropyHandle::new(Arc::clone(&services));
        Self {
            services,
            progress: Arc::new(McpProgressTracker::new()),
            subscriptions: Arc::new(McpSubscriptionHub::new()),
            policy_guard: policy,
            governance,
            nonce_source,
        }
    }

    // --- Narrow domain facades (delegate to internal AppServices) ---

    pub(crate) fn document_queries(&self) -> DocumentQueries<'_> {
        self.services.document_queries()
    }
    pub(crate) fn document_commands(&self) -> DocumentCommands<'_> {
        self.services.document_commands()
    }
    pub(crate) fn page_commands(&self) -> PageCommands<'_> {
        self.services.page_commands()
    }
    pub(crate) fn version_history(&self) -> VersionHistoryFacade<'_> {
        self.services.version_history()
    }
    pub(crate) fn proposal_workflow(&self) -> ProposalWorkflowFacade<'_> {
        self.services.proposal_workflow()
    }
    pub(crate) fn governance_drift(&self) -> GovernanceDriftFacade<'_> {
        self.services.governance_drift()
    }
    pub(crate) fn render_export(&self) -> RenderExportFacade<'_> {
        self.services.render_export()
    }
    pub(crate) fn auth_model(&self) -> AuthModelFacade<'_> {
        self.services.auth_model()
    }
    pub(crate) fn cloud_pricing(&self) -> CloudPricingFacade<'_> {
        self.services.cloud_pricing()
    }
    pub(crate) fn ai_architect(&self) -> AiArchitectFacade<'_> {
        self.services.ai_architect()
    }

    pub(crate) fn write_export_bytes(
        &self,
        rel_path: &str,
        bytes: &[u8],
    ) -> Result<String, ToolExecError> {
        self.governance.write_export_bytes(rel_path, bytes)
    }

    pub(crate) fn random_nonce_hex(&self) -> Result<String, ToolExecError> {
        self.nonce_source.random_nonce_hex()
    }

    // --- Policy / governance ---

    pub fn effective_policy(&self) -> EffectiveMcpPolicy {
        self.policy_guard.snapshot().effective_policy
    }
    pub fn policy_diagnostics(&self) -> PolicyDiagnosticsSnapshot {
        self.policy_guard.snapshot().diagnostics
    }
    pub fn lifecycle_state(&self) -> SessionLifecycleState {
        self.policy_guard.snapshot().lifecycle
    }
    pub fn client_name(&self) -> String {
        self.policy_guard.snapshot().client_name
    }
    pub fn min_log_level(&self) -> Option<McpLogLevel> {
        self.policy_guard.snapshot().min_log_level
    }
    pub fn tool_catalog(&self) -> &'static ToolCatalogView {
        self.policy_guard.snapshot().tool_catalog
    }
    pub(crate) fn set_workspace_root(&self, root: PathBuf) {
        let _ = self
            .policy_guard
            .configure(PolicyConfigUpdate::WorkspaceRoot(root));
    }
    pub(crate) fn set_mcp_apps_enabled(&self, enabled: bool) {
        let _ = self
            .policy_guard
            .configure(PolicyConfigUpdate::McpAppsEnabled(enabled));
    }
    pub(crate) fn set_runtime_descriptor(&self, descriptor: LoopbackRuntimeDescriptor) {
        let _ = self
            .policy_guard
            .configure(PolicyConfigUpdate::RuntimeDescriptor(descriptor));
    }
    pub(crate) fn apply_workspace_policy(
        &self,
        policy: Option<&WorkspacePolicySpec>,
    ) -> Result<(), ApplicationError> {
        self.policy_guard
            .configure(PolicyConfigUpdate::WorkspacePolicy(policy.cloned()))
    }
    pub(crate) fn set_trusted_waiver_loader(&self, loader: TrustedWaiverLoaderFn) {
        let _ = self
            .policy_guard
            .configure(PolicyConfigUpdate::TrustedWaiverLoader(loader));
    }
    pub fn set_read_only(&self, read_only: bool) {
        let _ = self
            .policy_guard
            .configure(PolicyConfigUpdate::ReadOnly(read_only));
    }
    pub fn set_toolsets(&self, enabled: BTreeSet<ToolToolset>) {
        let _ = self
            .policy_guard
            .configure(PolicyConfigUpdate::Toolsets(enabled));
    }
    pub fn set_tool_profile(&self, profile: ToolProfile) {
        let _ = self
            .policy_guard
            .configure(PolicyConfigUpdate::ToolProfile(profile));
    }
    pub(crate) fn set_lifecycle_ready_if_initializing(&self) {
        let _ = self
            .policy_guard
            .configure(PolicyConfigUpdate::MarkLifecycleReady);
    }
    pub(crate) fn with_control_mut<R>(
        &self,
        f: impl FnOnce(&mut SessionControlState) -> R,
    ) -> Option<R> {
        self.policy_guard.with_control_mut(f)
    }
    pub(crate) fn clone_scratch_control(&self, client_name: &str) -> Option<SessionControlState> {
        self.policy_guard.clone_scratch_control(client_name)
    }
    pub(super) fn ui_extension_active(&self, query: UiExtensionQuery<'_>) -> bool {
        self.policy_guard.ui_extension_active(query)
    }
    pub(crate) fn token_replay(&self, token_id: &str, mark: bool) -> bool {
        self.policy_guard.token_replay(token_id, mark)
    }
    pub(crate) fn check_export_path(&self, rel_path: &str) -> Result<String, ToolExecError> {
        self.governance.check_export_path(rel_path)
    }
    pub(crate) fn resolve_trusted_waivers(
        &self,
        doc_revision: u64,
        requested_ids: Option<&[String]>,
    ) -> Result<Vec<PolicyWaiver>, ToolExecError> {
        self.governance
            .resolve_trusted_waivers(doc_revision, requested_ids)
    }
    pub(crate) fn build_review_handoff(&self, doc_id: Option<&str>, proposal_id: &str) -> Value {
        self.governance.build_review_handoff(doc_id, proposal_id)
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
        self.governance
            .audit(actor, doc_id, action, status, details, now)
    }
    pub(crate) fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ToolExecError> {
        self.governance.list_audit_events(document_id, limit)
    }
    pub(crate) fn read_policy_resource_json(&self) -> Value {
        let policy = self.effective_policy();
        let diag = self.policy_diagnostics();
        read_policy_resource_json(
            &policy,
            diag.policy_status,
            diag.failure_code,
            diag.failed_closed,
            diag.ever_loaded_disk_policy,
        )
    }

    pub(crate) fn refresh_workspace_policy_outcome(&self) -> PolicyRefreshOutcome {
        let outcome = self.policy_guard.refresh_policy_state();
        if outcome.visibility_changed {
            self.subscriptions.notify_tools_list_changed();
        }
        outcome
    }

    // --- Progress & cancellation ---

    pub fn active_request_count(&self) -> usize {
        self.progress.active_request_count()
    }
    pub(crate) fn cancel_request(&self, request_id: &Value) {
        self.progress.cancel_request(request_id);
    }
    pub(crate) fn cancel_all_active(&self) {
        self.progress.cancel_all_active();
    }
    pub(crate) fn remove_pre_cancelled(&self, key: &str) -> bool {
        self.progress.remove_pre_cancelled(key)
    }
    pub(crate) fn register_active_request(
        &self,
        req_key: String,
        signal: McpCancelSignal,
    ) -> Result<bool, ()> {
        self.progress.register_active_request(req_key, signal)
    }
    pub(crate) fn finish_active_request(&self, req_key: &str) {
        self.progress.finish_active_request(req_key);
    }
    pub(crate) fn set_stdio_notify_sender(&self, tx: mpsc::Sender<String>) {
        self.progress.set_stdio_notify_sender(tx);
    }
    pub(crate) fn clear_stdio_notify_sender(&self) {
        self.progress.clear_stdio_notify_sender();
    }
    pub(crate) fn stdio_notify_sender(&self) -> Option<mpsc::Sender<String>> {
        self.progress.stdio_notify_sender()
    }
    pub(crate) fn try_claim_log_window(
        &self,
        now_ms: u64,
        min_interval_ms: u64,
        force: bool,
    ) -> bool {
        self.progress
            .try_claim_log_window(now_ms, min_interval_ms, force)
    }
    pub(crate) fn try_acquire_preview_permit(&self) -> Result<OwnedSemaphorePermit, ToolExecError> {
        self.progress.try_acquire_preview_permit()
    }
    pub(crate) async fn acquire_preview_permit(
        &self,
        cancel: &McpCancelSignal,
    ) -> Result<OwnedSemaphorePermit, ToolExecError> {
        self.progress.acquire_preview_permit(cancel).await
    }

    // --- Subscriptions ---

    pub fn subscriptions(&self) -> &McpSubscriptionHub {
        &self.subscriptions
    }
    pub fn active_subscriber_count(&self) -> usize {
        self.subscriptions.active_subscriber_count()
    }
    pub fn is_watcher_running(&self) -> bool {
        self.subscriptions.is_watcher_running()
    }
    pub(crate) fn rearm_subscriptions(&self) {
        self.subscriptions.rearm();
    }
    pub(crate) async fn register_modern_subscription(
        &self,
        owner_key: String,
        req_id: Value,
        lifecycle_enabled: bool,
        spec: ModernListenSpec,
    ) -> Result<
        (
            String,
            mpsc::Receiver<String>,
            Arc<tokio::sync::Notify>,
            SubscriptionCoreGuard,
        ),
        (i32, String),
    > {
        self.subscriptions
            .register_modern(
                Arc::clone(&self.services),
                owner_key,
                req_id,
                lifecycle_enabled,
                spec,
            )
            .await
    }
    pub(crate) fn register_legacy_subscription(
        &self,
        owner_key: &str,
        uri: &str,
        target: SubscribableTarget,
        tx_opt: Option<mpsc::Sender<String>>,
    ) -> Result<(), (i32, String)> {
        self.subscriptions
            .register_legacy(&self.services, owner_key, uri, target, tx_opt)
    }
    pub(crate) fn unregister_legacy_subscription(&self, owner_key: &str, uri: &str) -> bool {
        self.subscriptions.unregister_legacy(owner_key, uri)
    }
    pub(crate) fn unregister_subscription_owner(&self, owner_key: &str) -> usize {
        self.subscriptions.unregister_owner(owner_key)
    }
    pub(crate) fn begin_subscription_shutdown(&self) {
        self.subscriptions.begin_shutdown();
    }
    pub(crate) async fn shutdown_subscriptions_and_await(&self) {
        self.subscriptions.shutdown_and_await().await;
    }
}
