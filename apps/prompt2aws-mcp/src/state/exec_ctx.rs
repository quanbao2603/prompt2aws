//! Per-request execution snapshot and narrow policy/entropy views over `McpSharedState` (`S4-2`).

use std::sync::Arc;

use p2a_application::{
    AiArchitectFacade, AuthModelFacade, CloudPricingFacade, DocumentCommands, DocumentQueries,
    EffectiveMcpPolicy, GovernanceDriftFacade, PageCommands, PolicyWaiver, ProposalWorkflowFacade,
    RenderExportFacade, ToolCatalogView, VersionHistoryFacade,
};
use p2a_ports::{ApprovalActor, AuditEventRecord};
use serde_json::Value;

use super::policy_cache::PolicyRefreshOutcome;
use super::shared_state::McpSharedState;
use crate::era::{McpLogLevel, ProtocolEra};
use crate::progress::McpCancelSignal;
use crate::rpc_framing::ToolExecError;

/// Thin view over `McpSharedState` exposing narrow policy/audit/waiver operations for handlers.
#[derive(Clone, Copy)]
pub(crate) struct McpPolicyView<'a>(pub(crate) &'a McpSharedState);

impl McpPolicyView<'_> {
    pub(crate) fn effective_policy(self) -> EffectiveMcpPolicy {
        self.0.effective_policy()
    }

    pub(crate) fn audit(
        self,
        actor: &ApprovalActor,
        doc_id: Option<&str>,
        action: &str,
        status: &str,
        details: Value,
        now: u64,
    ) -> Result<(), ToolExecError> {
        self.0.audit(actor, doc_id, action, status, details, now)
    }

    pub(crate) fn build_review_handoff(self, doc_id: Option<&str>, proposal_id: &str) -> Value {
        self.0.build_review_handoff(doc_id, proposal_id)
    }

    pub(crate) fn check_export_path(self, rel_path: &str) -> Result<String, ToolExecError> {
        self.0.check_export_path(rel_path)
    }

    pub(crate) fn write_export_bytes(
        self,
        rel_path: &str,
        bytes: &[u8],
    ) -> Result<String, ToolExecError> {
        self.0.write_export_bytes(rel_path, bytes)
    }

    pub(crate) fn resolve_trusted_waivers(
        self,
        doc_revision: u64,
        requested_ids: Option<&[String]>,
    ) -> Result<Vec<PolicyWaiver>, ToolExecError> {
        self.0.resolve_trusted_waivers(doc_revision, requested_ids)
    }

    pub(crate) fn is_token_consumed(self, token_id: &str) -> bool {
        self.0.token_replay(token_id, false)
    }

    pub(crate) fn mark_token_consumed(self, token_id: String) {
        let _ = self.0.token_replay(&token_id, true);
    }

    pub(crate) fn list_audit_events(
        self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ToolExecError> {
        self.0.list_audit_events(document_id, limit)
    }
}

/// Thin view over `McpSharedState` exposing CSPRNG nonce generation for handlers.
#[derive(Clone, Copy)]
pub(crate) struct McpEntropyView<'a>(pub(crate) &'a McpSharedState);

impl McpEntropyView<'_> {
    pub(crate) fn random_nonce_hex(self) -> Result<String, ToolExecError> {
        self.0.random_nonce_hex()
    }
}

/// Thin per-request execution snapshot passed to async and `spawn_blocking` workers (`S4-2`).
#[derive(Clone, Debug)]
pub struct McpExecutionContext {
    shared: Arc<McpSharedState>,
    actor: ApprovalActor,
    legacy_mcp_apps_override: Option<bool>,
}

impl McpExecutionContext {
    pub(crate) fn new(
        shared: Arc<McpSharedState>,
        actor: ApprovalActor,
        legacy_mcp_apps_override: Option<bool>,
    ) -> Self {
        Self {
            shared,
            actor,
            legacy_mcp_apps_override,
        }
    }

    pub(crate) fn for_shared(shared: Arc<McpSharedState>) -> Self {
        let client = shared.client_name();
        Self::new(shared, ApprovalActor::McpAgent { client }, None)
    }

    pub fn actor(&self) -> ApprovalActor {
        self.actor.clone()
    }

    pub(crate) fn policy_view(&self) -> McpPolicyView<'_> {
        McpPolicyView(self.shared.as_ref())
    }

    pub(crate) fn nonce_view(&self) -> McpEntropyView<'_> {
        McpEntropyView(self.shared.as_ref())
    }

    pub(crate) fn document_queries(&self) -> DocumentQueries<'_> {
        self.shared.document_queries()
    }

    pub(crate) fn document_commands(&self) -> DocumentCommands<'_> {
        self.shared.document_commands()
    }

    pub(crate) fn page_commands(&self) -> PageCommands<'_> {
        self.shared.page_commands()
    }

    pub(crate) fn version_history(&self) -> VersionHistoryFacade<'_> {
        self.shared.version_history()
    }

    pub(crate) fn proposal_workflow(&self) -> ProposalWorkflowFacade<'_> {
        self.shared.proposal_workflow()
    }

    pub(crate) fn governance_drift(&self) -> GovernanceDriftFacade<'_> {
        self.shared.governance_drift()
    }

    pub(crate) fn render_export(&self) -> RenderExportFacade<'_> {
        self.shared.render_export()
    }

    pub(crate) fn auth_model(&self) -> AuthModelFacade<'_> {
        self.shared.auth_model()
    }

    pub(crate) fn cloud_pricing(&self) -> CloudPricingFacade<'_> {
        self.shared.cloud_pricing()
    }

    pub(crate) fn ai_architect(&self) -> AiArchitectFacade<'_> {
        self.shared.ai_architect()
    }

    pub(crate) fn effective_policy(&self) -> EffectiveMcpPolicy {
        self.shared.effective_policy()
    }

    pub(crate) fn tool_catalog(&self) -> &'static ToolCatalogView {
        self.shared.tool_catalog()
    }

    pub(crate) fn mcp_apps_active_for_era(&self, era: ProtocolEra, params: &Value) -> bool {
        self.shared
            .ui_extension_active(super::policy_cache::UiExtensionQuery::McpAppsForEra {
                era,
                params,
                legacy_override: self.legacy_mcp_apps_override,
            })
    }

    pub(crate) fn mcp_apps_active_for_params(&self, params: &Value) -> bool {
        self.shared
            .ui_extension_active(super::policy_cache::UiExtensionQuery::McpAppsForParams {
                params,
                legacy_override: self.legacy_mcp_apps_override,
            })
    }

    pub(crate) fn antigravity_ui_active_for_era(&self, era: ProtocolEra, params: &Value) -> bool {
        self.shared.ui_extension_active(
            super::policy_cache::UiExtensionQuery::AntigravityUiForEra { era, params },
        )
    }

    pub(crate) fn read_policy_resource_json(&self) -> Value {
        self.shared.read_policy_resource_json()
    }

    pub(crate) fn try_acquire_preview_permit(
        &self,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, ToolExecError> {
        self.shared.try_acquire_preview_permit()
    }

    pub(crate) async fn acquire_preview_permit(
        &self,
        cancel: &McpCancelSignal,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, ToolExecError> {
        self.shared.acquire_preview_permit(cancel).await
    }

    pub(crate) fn refresh_workspace_policy_outcome(&self) -> PolicyRefreshOutcome {
        self.shared.refresh_workspace_policy_outcome()
    }

    pub(crate) fn finish_active_request(&self, req_key: &str) {
        self.shared.finish_active_request(req_key);
    }

    pub(crate) fn stdio_notify_sender(&self) -> Option<tokio::sync::mpsc::Sender<String>> {
        self.shared.stdio_notify_sender()
    }

    pub(crate) fn min_log_level(&self) -> Option<McpLogLevel> {
        self.shared.min_log_level()
    }

    pub(crate) fn try_claim_log_window(
        &self,
        now_ms: u64,
        min_interval_ms: u64,
        force: bool,
    ) -> bool {
        self.shared
            .try_claim_log_window(now_ms, min_interval_ms, force)
    }
}
