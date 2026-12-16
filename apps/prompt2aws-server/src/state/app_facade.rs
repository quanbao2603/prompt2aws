//! Application facade & workspace policy sub-state extracted by Axum routes (`S4-1`).

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use p2a_application::facades::{
    AiArchitectFacade, AuthModelFacade, CloudPricingFacade, DocumentCommands, DocumentQueries,
    GovernanceDriftFacade, PageCommands, ProposalWorkflowFacade, RenderExportFacade,
    VersionHistoryFacade, WorkspacePolicyFacade,
};
use p2a_application::{AppServices, CatalogService, WorkspacePolicySpec, WorkspaceWaiverSnapshot};

use crate::dto::ApiError;
use crate::state_policy::{WorkspacePolicyOutcome, WorkspacePolicyTracker};

struct AppFacadeInner {
    services: Arc<AppServices>,
    static_web_dir: Option<PathBuf>,
    policy_tracker: RwLock<WorkspacePolicyTracker>,
}

impl std::fmt::Debug for AppFacadeInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppFacadeState")
            .field("services", &self.services)
            .field("static_web_dir", &self.static_web_dir)
            .finish()
    }
}

/// Narrow Axum `FromRef` sub-state wrapping `Arc<AppServices>` facades, optional static web dir,
/// and the sticky fail-closed workspace policy tracker.
#[derive(Debug, Clone)]
pub struct AppFacadeState {
    inner: Arc<AppFacadeInner>,
}

impl AppFacadeState {
    pub fn new(services: Arc<AppServices>, static_web_dir: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(AppFacadeInner {
                services,
                static_web_dir,
                policy_tracker: RwLock::new(WorkspacePolicyTracker::default()),
            }),
        }
    }

    pub fn services(&self) -> &Arc<AppServices> {
        &self.inner.services
    }

    pub fn services_arc(&self) -> Arc<AppServices> {
        Arc::clone(&self.inner.services)
    }

    pub fn static_web_dir(&self) -> Option<&PathBuf> {
        self.inner.static_web_dir.as_ref()
    }

    pub fn clone_static_web_dir(&self) -> Option<PathBuf> {
        self.inner.static_web_dir.clone()
    }

    pub fn catalog(&self) -> &Arc<CatalogService> {
        &self.inner.services.catalog
    }

    pub fn document_commands(&self) -> DocumentCommands<'_> {
        self.inner.services.document_commands()
    }

    pub fn document_queries(&self) -> DocumentQueries<'_> {
        self.inner.services.document_queries()
    }

    pub fn page_commands(&self) -> PageCommands<'_> {
        self.inner.services.page_commands()
    }

    pub fn version_history(&self) -> VersionHistoryFacade<'_> {
        self.inner.services.version_history()
    }

    pub fn proposal_workflow(&self) -> ProposalWorkflowFacade<'_> {
        self.inner.services.proposal_workflow()
    }

    pub fn ai_architect(&self) -> AiArchitectFacade<'_> {
        self.inner.services.ai_architect()
    }

    pub fn render_export(&self) -> RenderExportFacade<'_> {
        self.inner.services.render_export()
    }

    pub fn governance_drift(&self) -> GovernanceDriftFacade<'_> {
        self.inner.services.governance_drift()
    }

    pub fn cloud_pricing(&self) -> CloudPricingFacade<'_> {
        self.inner.services.cloud_pricing()
    }

    pub fn auth_model(&self) -> AuthModelFacade<'_> {
        self.inner.services.auth_model()
    }

    pub fn workspace_policy(&self) -> WorkspacePolicyFacade<'_> {
        self.inner.services.workspace_policy()
    }

    pub fn set_workspace_root(&self, _root: PathBuf) {
        if let Ok(mut guard) = self.inner.policy_tracker.write() {
            let _ = guard.refresh_and_resolve(&self.inner.services);
        }
    }

    /// Evaluates `.prompt2aws/mcp-policy.yaml` with sticky fail-closed tracking via `WorkspacePolicyFacade`.
    pub fn resolve_workspace_policy_spec(&self) -> Result<Option<WorkspacePolicySpec>, ApiError> {
        let mut guard = self.inner.policy_tracker.write().map_err(|_| {
            ApiError::new(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "POLICY_LOCK_POISONED",
                "workspace policy lock unavailable",
                false,
            )
        })?;
        match guard.refresh_and_resolve(&self.inner.services)? {
            WorkspacePolicyOutcome::Absent => Ok(None),
            WorkspacePolicyOutcome::Loaded { spec } => Ok(Some(spec)),
            WorkspacePolicyOutcome::FailedClosed { code, message } => Err(ApiError::new(
                axum::http::StatusCode::FORBIDDEN,
                code,
                message,
                false,
            )),
        }
    }

    /// Resolves the active workspace policy `governance.monthly_budget_usd` ceiling using a
    /// single atomic snapshot per call; fails closed (`403`) on invalid/symlink/deleted policy.
    pub fn resolve_policy_budget_usd(&self) -> Result<Option<f64>, ApiError> {
        Ok(self
            .resolve_workspace_policy_spec()?
            .and_then(|spec| spec.governance.monthly_budget_usd))
    }

    /// Loads workspace policy `governance.default_waivers_file` and any configured waivers (`W-P2-1`).
    pub fn load_workspace_waivers_snapshot(&self) -> Result<WorkspaceWaiverSnapshot, ApiError> {
        let _ = self.resolve_workspace_policy_spec()?;
        self.inner
            .services
            .governance_drift()
            .waivers()
            .load_configured_snapshot()
            .map_err(ApiError::from_app)
    }
}
