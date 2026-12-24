//! Workspace governance gate for MCP tool exports, trusted waivers, handoff links, and audit trail (`S4-2`).
//!
//! Owns the composed [`AppServices`], [`McpPolicyGuard`], workspace environment, and
//! injected path-safe atomic export writer so `McpSharedState` remains a thin coordinator.

use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use p2a_application::{AppServices, PolicyWaiver};
use p2a_ports::{ApprovalActor, AuditEventRecord};
use serde_json::Value;

use super::policy_guard::{McpPolicyGuard, PolicyWorkspaceEnv};
use super::policy_loader::{build_review_handoff_value, check_effective_export_path};
use crate::budget::whitelist_audit_details;
use crate::rpc_framing::ToolExecError;

/// Injected path-safe atomic workspace export writer supplied by the composition root (`main.rs`).
pub type ExportWriteFn = Arc<dyn Fn(&Path, &[u8]) -> Result<PathBuf, String> + Send + Sync>;

/// Cohesive MCP governance gate combining policy validation, atomic exports, waivers, and audit (`S4-2`).
pub(super) struct McpGovernanceGate {
    services: Arc<AppServices>,
    policy_guard: Arc<McpPolicyGuard>,
    workspace_env: Arc<Mutex<PolicyWorkspaceEnv>>,
    export_writer: ExportWriteFn,
}

impl McpGovernanceGate {
    pub(super) fn new(
        services: Arc<AppServices>,
        policy_guard: Arc<McpPolicyGuard>,
        workspace_env: Arc<Mutex<PolicyWorkspaceEnv>>,
        export_writer: ExportWriteFn,
    ) -> Self {
        Self {
            services,
            policy_guard,
            workspace_env,
            export_writer,
        }
    }

    pub(super) fn check_export_path(&self, rel_path: &str) -> Result<String, ToolExecError> {
        let policy = self.policy_guard.effective_policy();
        check_effective_export_path(&policy, rel_path)
    }

    pub(super) fn write_export_bytes(
        &self,
        rel_path: &str,
        bytes: &[u8],
    ) -> Result<String, ToolExecError> {
        let normalized = self.check_export_path(rel_path)?;
        let _written_abs = (self.export_writer)(Path::new(&normalized), bytes)
            .map_err(|e| ToolExecError::policy_denied("PATH_TRAVERSAL_BLOCKED", e))?;
        Ok(normalized)
    }

    pub(super) fn resolve_trusted_waivers(
        &self,
        doc_revision: u64,
        requested_ids: Option<&[String]>,
    ) -> Result<Vec<PolicyWaiver>, ToolExecError> {
        let loader = self
            .workspace_env
            .lock()
            .map_err(|_| ToolExecError::internal("LOCK_ERROR", "waiver loader lock failed"))?
            .trusted_waiver_loader();
        if let Some(f) = loader {
            return f(doc_revision, requested_ids);
        }
        let outcome = self.policy_guard.refresh_policy_state();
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

    pub(super) fn build_review_handoff(&self, doc_id: Option<&str>, proposal_id: &str) -> Value {
        let (ws, desc) = self
            .workspace_env
            .lock()
            .ok()
            .map(|env| env.handoff_inputs())
            .unwrap_or((None, None));
        build_review_handoff_value(
            &self.services,
            ws.as_deref(),
            desc.as_ref(),
            doc_id,
            proposal_id,
        )
    }

    pub(super) fn audit(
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

    pub(super) fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ToolExecError> {
        self.services
            .workspace_policy()
            .list_audit_events(document_id, limit)
            .map_err(ToolExecError::from_app_err)
    }
}
