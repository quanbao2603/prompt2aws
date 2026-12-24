//! Narrow inbound `GovernanceDriftPort` implementation and live AWS / MiniStack governance
//! scan & reconcile methods for [`super::governance::GovernanceDriftFacade`] (`S2-2`).

use p2a_iac::TerraformBundle;
use p2a_ports::{
    CancellationCheck, CloudTargetKind, LiveGovernanceReport, LiveGovernanceScanRequest,
    LiveGovernanceSourceReport, LiveGovernanceSourceStatus, WaWorkloadSummary,
    WorkspaceIacFileEntry,
};
use p2a_schema::ArchitectureDocument;
use p2a_simulation::SimulationConfig;
use p2a_validator::ValidatorOptions;

use super::governance::{GovernanceDriftFacade, GovernanceDriftPort};
use crate::governance_service::{
    reconcile_review, ArchitectureReviewBundle, LiveGovernanceReviewBundle, ReviewDocumentRequest,
};
use crate::render_export::iac_service::IacTargetFormat;
use crate::render_export::simulation_service::SimulationOutcome;
use crate::runtime_runs::drift_sync::{
    DriftCompareDirectionalRequest, DriftComparePathOutcome, DriftRecoveryOutcome,
    DriftSyncApplyOutcome, DriftSyncApplyRequest, WebDriftCompareOutcome, WebDriftCompareRequest,
};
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

pub(super) fn unconfigured_live_governance_report(
    request: &LiveGovernanceScanRequest,
) -> LiveGovernanceReport {
    let sources = if request.sources.is_empty() {
        LiveGovernanceScanRequest::default().sources
    } else {
        request.sources.clone()
    };
    let message =
        "live AWS governance is not configured; build with the aws-live feature to enable it";
    let source_reports = sources
        .into_iter()
        .map(|source| {
            (
                source.as_str().to_string(),
                LiveGovernanceSourceReport {
                    source,
                    status: LiveGovernanceSourceStatus::NotConfigured,
                    findings: Vec::new(),
                    compliance_items: Vec::new(),
                    wa_summary: None,
                    error: Some(message.to_string()),
                },
            )
        })
        .collect();
    LiveGovernanceReport {
        target_kind: CloudTargetKind::AwsLive,
        region: request.region.clone(),
        source_reports,
        findings: Vec::new(),
        compliance_items: Vec::new(),
        wa_summary: None,
        partial_failures: vec![message.to_string()],
        truncated_at_limit: false,
    }
}

impl<'a> GovernanceDriftFacade<'a> {
    pub async fn scan_live_governance(
        &self,
        request: LiveGovernanceScanRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<LiveGovernanceReport, ApplicationError> {
        let Some(port) = self.cloud_governance else {
            return Ok(unconfigured_live_governance_report(&request));
        };
        port.scan(request, cancel)
            .await
            .map_err(ApplicationError::Port)
    }

    pub async fn review_document_with_live_governance(
        &self,
        review_request: ReviewDocumentRequest<'_>,
        live_request: LiveGovernanceScanRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<LiveGovernanceReviewBundle, ApplicationError> {
        let doc = review_request.doc;
        let offline = self.review_document_with_budget_policy(review_request)?;
        let live = self.scan_live_governance(live_request, cancel).await?;
        Ok(reconcile_review(doc, offline, live))
    }

    pub async fn list_wa_workloads(
        &self,
        request: LiveGovernanceScanRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<Vec<WaWorkloadSummary>, ApplicationError> {
        let Some(port) = self.cloud_governance else {
            return Err(ApplicationError::Port(
                p2a_ports::PortError::not_configured("live AWS governance is not configured"),
            ));
        };
        port.list_wa_workloads(request, cancel)
            .await
            .map_err(ApplicationError::Port)
    }
}
