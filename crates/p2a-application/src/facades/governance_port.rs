//! Narrow inbound `GovernanceDriftPort` implementation for [`GovernanceDriftFacade`] (`S2-2`).

use p2a_iac::TerraformBundle;
use p2a_ports::{CancellationCheck, WorkspaceIacFileEntry};
use p2a_schema::ArchitectureDocument;
use p2a_simulation::SimulationConfig;
use p2a_validator::ValidatorOptions;

use super::governance::{GovernanceDriftFacade, GovernanceDriftPort};
use crate::drift_sync::{
    DriftCompareDirectionalRequest, DriftComparePathOutcome, DriftRecoveryOutcome,
    DriftSyncApplyOutcome, DriftSyncApplyRequest, WebDriftCompareOutcome, WebDriftCompareRequest,
};
use crate::governance_service::{ArchitectureReviewBundle, ReviewDocumentRequest};
use crate::iac_service::IacTargetFormat;
use crate::simulation_service::SimulationOutcome;
use crate::ApplicationError;

impl GovernanceDriftPort for GovernanceDriftFacade<'_> {
    fn review_document_with_budget_policy(
        &self,
        req: ReviewDocumentRequest<'_>,
    ) -> Result<ArchitectureReviewBundle, ApplicationError> {
        Self::review_document_with_budget_policy(self, req)
    }

    fn list_workspace_iac_files(&self) -> Result<Vec<WorkspaceIacFileEntry>, ApplicationError> {
        Self::list_workspace_iac_files(self)
    }

    fn read_workspace_iac_file(
        &self,
        rel_path: &str,
        max_bytes: usize,
    ) -> Result<String, ApplicationError> {
        Self::read_workspace_iac_file(self, rel_path, max_bytes)
    }

    fn compare_drift_directional_from_workspace_path(
        &self,
        req: &DriftCompareDirectionalRequest,
    ) -> Result<DriftComparePathOutcome, ApplicationError> {
        Self::compare_drift_directional_from_workspace_path(self, req)
    }

    fn create_web_drift_comparison_proposal(
        &self,
        req: &WebDriftCompareRequest,
    ) -> Result<WebDriftCompareOutcome, ApplicationError> {
        Self::create_web_drift_comparison_proposal(self, req)
    }

    fn apply_drift_sync(
        &self,
        req: &DriftSyncApplyRequest,
    ) -> Result<DriftSyncApplyOutcome, ApplicationError> {
        Self::apply_drift_sync(self, req)
    }

    fn recover_drift_sync_intents(
        &self,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<DriftRecoveryOutcome, ApplicationError> {
        Self::recover_drift_sync_intents(self, now_epoch_secs, limit)
    }

    fn generate_iac_bundle(
        &self,
        doc: &ArchitectureDocument,
        page_id: Option<&str>,
        format: IacTargetFormat,
        validator_options: ValidatorOptions,
    ) -> Result<TerraformBundle, ApplicationError> {
        Self::generate_iac_bundle(self, doc, page_id, format, validator_options)
    }

    fn simulate_architecture(
        &self,
        doc: &ArchitectureDocument,
        config: &SimulationConfig,
        validator_options: ValidatorOptions,
        cancel: &dyn CancellationCheck,
    ) -> Result<SimulationOutcome, ApplicationError> {
        Self::simulate_architecture(self, doc, config, validator_options, cancel)
    }
}
