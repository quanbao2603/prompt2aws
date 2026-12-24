//! Read-only / stateless compute service facade shared across all CLI runtime modes.
//!
//! Deliberately exposes ZERO persistence writes, workspace FS writes, keyring writes,
//! catalog sync writes, or write-lease acquisition.
//! Intentionally free of `p2a_infrastructure` imports (`Gate 2`).

use std::sync::Arc;

use p2a_application::{
    AppServices, ApplicationError, SimulationConfig, SimulationOutcome, ValidatorOptions,
};
use p2a_ports::{CancellationCheck, ReleaseCheckRequest, ReleaseCheckResult};
use p2a_schema::ArchitectureDocument;

use crate::cli_types::CliFailure;
use crate::composition_ws_fs::validate_workspace_relative_str;

mod cloud_ai;
mod governance_iac;
mod render_catalog;

/// Owned read-only compute facade for `'static` background tasks such as `tokio::task::spawn_blocking`.
#[derive(Clone)]
pub struct OwnedCliReadServices(Arc<AppServices>);

impl OwnedCliReadServices {
    pub(crate) fn new(services: Arc<AppServices>) -> Self {
        Self(services)
    }

    pub fn simulate_architecture(
        &self,
        doc: &ArchitectureDocument,
        config: &SimulationConfig,
        validator_options: ValidatorOptions,
        cancel: &dyn CancellationCheck,
    ) -> Result<SimulationOutcome, ApplicationError> {
        self.0
            .governance_drift()
            .simulate_architecture(doc, config, validator_options, cancel)
    }
}

/// Read-only / stateless compute service facade shared across all CLI runtime modes.
///
/// Deliberately exposes ZERO persistence writes, workspace FS writes, keyring writes,
/// catalog sync writes, or write-lease acquisition.
#[derive(Clone, Copy)]
pub struct CliReadServices<'a>(pub(super) &'a Arc<AppServices>);

impl<'a> CliReadServices<'a> {
    pub(crate) fn new(services: &'a Arc<AppServices>) -> Self {
        Self(services)
    }

    pub fn to_owned_reader(self) -> OwnedCliReadServices {
        OwnedCliReadServices::new(Arc::clone(self.0))
    }

    pub(crate) fn read_workspace_rel_bounded(
        &self,
        rel_path: &str,
        max_bytes: usize,
        label: &str,
    ) -> Result<Option<String>, CliFailure> {
        let _ = validate_workspace_relative_str(rel_path, label)?;
        self.0
            .workspace_policy()
            .read_optional_workspace_rel_file(rel_path, max_bytes)
            .map_err(|err| CliFailure::from_application_error(&err))
    }

    /// Checks official GitHub Releases metadata without acquiring a write lease or mutating disk.
    pub fn check_release_update(
        &self,
        req: &ReleaseCheckRequest,
        allow_repo_override: bool,
        cancel: &dyn CancellationCheck,
    ) -> Result<ReleaseCheckResult, ApplicationError> {
        let policy_facade = self.0.workspace_policy();
        let Some(svc) = policy_facade.release_update() else {
            return Err(ApplicationError::Port(
                p2a_ports::PortError::not_configured("ReleaseUpdatePort is not configured"),
            ));
        };
        svc.check_latest(req, allow_repo_override, cancel)
    }
}
