//! Narrow workspace-policy, waiver, audit-trail, and catalog-admin facade (`S2-2`, `S2-4`, `S2-7`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalActor, ApprovalDecision, AuditEventRecord, CatalogArchiveSyncPort, ClockPort,
    PolicyPort, PortErrorCategory, ProposedAction, ReleaseUpdatePort, WorkspaceFileReadPort,
    WorkspaceLeasePort,
};

use crate::catalog_service::CatalogAdminService;
use crate::catalog_service::CatalogService;
use crate::governance_service::waivers::WaiverService;
use crate::workspace_policy::audit_trail::AuditTrailService;
use crate::workspace_policy::release_update::ReleaseUpdateService;
use crate::workspace_policy::{
    EffectiveMcpPolicy, GovernanceFailOn, McpPolicyRequest, StickyPolicySnapshot, ToolCatalogView,
    WorkspacePolicyService, WorkspacePolicySpec,
};
use crate::ApplicationError;

/// Narrow inbound port for workspace MCP/CLI policies, waivers, audit trail, and catalog sync admin (`S2-2`).
pub trait WorkspacePolicyPort {
    fn evaluate_approval(&self, actor: &ApprovalActor, action: &ProposedAction)
        -> ApprovalDecision;

    fn load_workspace_policy(
        &self,
        catalog: Option<&ToolCatalogView>,
    ) -> Result<Option<WorkspacePolicySpec>, ApplicationError>;

    fn evaluate_tools(
        &self,
        request: &McpPolicyRequest,
        policy: Option<&WorkspacePolicySpec>,
        catalog: &ToolCatalogView,
    ) -> Result<EffectiveMcpPolicy, ApplicationError>;

    fn evaluate_governance_fail_on(
        &self,
        cli_explicit: Option<GovernanceFailOn>,
        policy: Option<&WorkspacePolicySpec>,
    ) -> Result<GovernanceFailOn, ApplicationError>;

    fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ApplicationError>;

    fn record_audit_event(
        &self,
        document_id: Option<&str>,
        actor: &ApprovalActor,
        action: &str,
        status: &str,
        details: serde_json::Value,
        now_epoch_secs: u64,
    ) -> Result<(), ApplicationError>;
}

/// Cohesive facade managing approval policy, workspace MCP policy evaluation, waivers, audit trail,
/// and catalog admin sync (`S2-2`, `S2-4`, `S2-7`).
#[derive(Clone)]
pub struct WorkspacePolicyFacade<'a> {
    pub(crate) policy: &'a dyn PolicyPort,
    pub(crate) audit_trail: &'a AuditTrailService,
    pub(crate) catalog: &'a Arc<CatalogService>,
    pub(crate) workspace_files: Option<&'a Arc<dyn WorkspaceFileReadPort>>,
    pub(crate) waivers: WaiverService,
    pub(crate) catalog_archive_sync: Option<&'a Arc<dyn CatalogArchiveSyncPort>>,
    pub(crate) release_update: Option<&'a Arc<dyn ReleaseUpdatePort>>,
    pub(crate) workspace_lease: Option<&'a Arc<dyn WorkspaceLeasePort>>,
    pub(crate) clock: Option<&'a Arc<dyn ClockPort>>,
}

impl std::fmt::Debug for WorkspacePolicyFacade<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspacePolicyFacade").finish()
    }
}

impl WorkspacePolicyFacade<'_> {
    pub fn policy_service(&self) -> WorkspacePolicyService {
        WorkspacePolicyService::new()
    }

    pub fn waivers(&self) -> &WaiverService {
        &self.waivers
    }

    pub fn catalog_admin(&self) -> CatalogAdminService {
        CatalogAdminService::new(Arc::clone(self.catalog), self.catalog_archive_sync.cloned())
    }

    pub fn release_update(&self) -> Option<ReleaseUpdateService<'_>> {
        Some(ReleaseUpdateService {
            release_update: self.release_update,
            workspace_lease: self.workspace_lease?,
            audit_trail: self.audit_trail,
            clock: self.clock?,
        })
    }

    pub fn evaluate_approval(
        &self,
        actor: &ApprovalActor,
        action: &ProposedAction,
    ) -> ApprovalDecision {
        self.policy.evaluate_approval(actor, action)
    }

    pub fn load_workspace_policy(
        &self,
        catalog: Option<&ToolCatalogView>,
    ) -> Result<Option<WorkspacePolicySpec>, ApplicationError> {
        let Some(files) = self.workspace_files else {
            return Ok(None);
        };
        self.policy_service()
            .load_workspace_policy(files.as_ref(), catalog)
    }

    pub fn refresh_sticky_policy(
        &self,
        request: &McpPolicyRequest,
        catalog: Option<&ToolCatalogView>,
        previous: Option<&StickyPolicySnapshot>,
    ) -> Result<StickyPolicySnapshot, ApplicationError> {
        let Some(files) = self.workspace_files else {
            let eff = match catalog {
                Some(cat) => self.policy_service().evaluate_tools(request, None, cat)?,
                None => EffectiveMcpPolicy::fail_closed_empty(),
            };
            return Ok(StickyPolicySnapshot {
                effective_policy: eff,
                ..StickyPolicySnapshot::default()
            });
        };
        Ok(self
            .policy_service()
            .refresh_sticky_policy_optional_catalog(files.as_ref(), request, catalog, previous))
    }

    pub fn evaluate_tools(
        &self,
        request: &McpPolicyRequest,
        policy: Option<&WorkspacePolicySpec>,
        catalog: &ToolCatalogView,
    ) -> Result<EffectiveMcpPolicy, ApplicationError> {
        self.policy_service()
            .evaluate_tools(request, policy, catalog)
    }

    pub fn evaluate_governance_fail_on(
        &self,
        cli_explicit: Option<GovernanceFailOn>,
        policy: Option<&WorkspacePolicySpec>,
    ) -> Result<GovernanceFailOn, ApplicationError> {
        self.policy_service()
            .evaluate_governance_fail_on(cli_explicit, policy)
    }

    pub fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ApplicationError> {
        self.audit_trail.list_events(document_id, limit)
    }

    pub fn read_optional_workspace_rel_file(
        &self,
        rel_path: &str,
        max_bytes: usize,
    ) -> Result<Option<String>, ApplicationError> {
        let Some(files) = self.workspace_files else {
            return Ok(None);
        };
        match files.read_bounded_rel_file(rel_path, max_bytes) {
            Ok(raw) => Ok(Some(raw)),
            Err(err) if err.category == PortErrorCategory::NotFound => Ok(None),
            Err(err) => Err(ApplicationError::Port(err)),
        }
    }

    pub fn record_audit_event(
        &self,
        document_id: Option<&str>,
        actor: &ApprovalActor,
        action: &str,
        status: &str,
        details: serde_json::Value,
        now_epoch_secs: u64,
    ) -> Result<(), ApplicationError> {
        self.audit_trail
            .record_event(document_id, actor, action, status, details, now_epoch_secs)
    }
}

impl WorkspacePolicyPort for WorkspacePolicyFacade<'_> {
    fn evaluate_approval(
        &self,
        actor: &ApprovalActor,
        action: &ProposedAction,
    ) -> ApprovalDecision {
        Self::evaluate_approval(self, actor, action)
    }

    fn load_workspace_policy(
        &self,
        catalog: Option<&ToolCatalogView>,
    ) -> Result<Option<WorkspacePolicySpec>, ApplicationError> {
        Self::load_workspace_policy(self, catalog)
    }

    fn evaluate_tools(
        &self,
        request: &McpPolicyRequest,
        policy: Option<&WorkspacePolicySpec>,
        catalog: &ToolCatalogView,
    ) -> Result<EffectiveMcpPolicy, ApplicationError> {
        Self::evaluate_tools(self, request, policy, catalog)
    }

    fn evaluate_governance_fail_on(
        &self,
        cli_explicit: Option<GovernanceFailOn>,
        policy: Option<&WorkspacePolicySpec>,
    ) -> Result<GovernanceFailOn, ApplicationError> {
        Self::evaluate_governance_fail_on(self, cli_explicit, policy)
    }

    fn list_audit_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, ApplicationError> {
        Self::list_audit_events(self, document_id, limit)
    }

    fn record_audit_event(
        &self,
        document_id: Option<&str>,
        actor: &ApprovalActor,
        action: &str,
        status: &str,
        details: serde_json::Value,
        now_epoch_secs: u64,
    ) -> Result<(), ApplicationError> {
        Self::record_audit_event(
            self,
            document_id,
            actor,
            action,
            status,
            details,
            now_epoch_secs,
        )
    }
}
