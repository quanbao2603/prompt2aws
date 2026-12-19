//! Narrow Well-Architected governance, drift sync, IaC bundle, and simulation facade (`S2-2`).

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_drift::SourceOfTruthPolicy;
use p2a_iac::{HclValidationReport, IacImportPreview, TerraformBundle};
use p2a_ports::{
    BulkPricingSnapshotData, CancellationCheck, CloudGovernancePort, CloudTargetKind,
    IacCliValidatorPort, LiveGovernanceReport, LiveGovernanceScanRequest,
    LiveGovernanceSourceReport, LiveGovernanceSourceStatus, WaWorkloadSummary,
    WorkspaceIacFileEntry, WorkspaceIacReader,
};
use p2a_schema::patch::{PatchActor, TopologyPatch};
use p2a_schema::ArchitectureDocument;
use p2a_simulation::SimulationConfig;
use p2a_validator::ValidatorOptions;
use p2a_well_architected::PolicyWaiver;

use crate::catalog_service::CatalogService;
use crate::drift_sync::{
    DriftCompareDirectionalRequest, DriftComparePathOutcome, DriftComparePathRequest,
    DriftCoordinatorConfig, DriftRecoveryOutcome, DriftSyncApplyOutcome, DriftSyncApplyRequest,
    DriftSyncCoordinator, WebDriftCompareOutcome, WebDriftCompareRequest,
};
use crate::governance_report::GovernanceReportService;
use crate::governance_service::{
    reconcile_review, ArchitectureGovernanceService, ArchitectureReviewBundle,
    CompareDiagramIacRequest, FindingAutoFixPreview, FindingAutoFixRequest,
    LiveGovernanceReviewBundle, PatchGuardrailPreview, PreviewPatchGuardrailsRequest,
    ReviewDocumentRequest, SourceComparisonBundle,
};
use crate::iac_service::{IacService, IacTargetFormat, SandboxHclValidationResult};
use crate::simulation_service::{SimulationOutcome, SimulationService};
use crate::waivers::WaiverService;
use crate::ApplicationError;

/// Narrow inbound port for Well-Architected review, SARIF/PR reports, drift sync, IaC, and simulation (`S2-2`).
pub trait GovernanceDriftPort {
    fn review_document_with_budget_policy(
        &self,
        req: ReviewDocumentRequest<'_>,
    ) -> Result<ArchitectureReviewBundle, ApplicationError>;

    fn list_workspace_iac_files(&self) -> Result<Vec<WorkspaceIacFileEntry>, ApplicationError>;

    fn read_workspace_iac_file(
        &self,
        rel_path: &str,
        max_bytes: usize,
    ) -> Result<String, ApplicationError>;

    fn compare_drift_directional_from_workspace_path(
        &self,
        req: &DriftCompareDirectionalRequest,
    ) -> Result<DriftComparePathOutcome, ApplicationError>;

    fn create_web_drift_comparison_proposal(
        &self,
        req: &WebDriftCompareRequest,
    ) -> Result<WebDriftCompareOutcome, ApplicationError>;

    fn apply_drift_sync(
        &self,
        req: &DriftSyncApplyRequest,
    ) -> Result<DriftSyncApplyOutcome, ApplicationError>;

    fn recover_drift_sync_intents(
        &self,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<DriftRecoveryOutcome, ApplicationError>;

    fn generate_iac_bundle(
        &self,
        doc: &ArchitectureDocument,
        page_id: Option<&str>,
        format: IacTargetFormat,
        validator_options: ValidatorOptions,
    ) -> Result<TerraformBundle, ApplicationError>;

    fn simulate_architecture(
        &self,
        doc: &ArchitectureDocument,
        config: &SimulationConfig,
        validator_options: ValidatorOptions,
        cancel: &dyn CancellationCheck,
    ) -> Result<SimulationOutcome, ApplicationError>;
}

/// Cohesive facade unifying governance reviews, waivers, SARIF/PR reports, drift sync, IaC, and simulation (`S2-2`).
#[derive(Clone)]
pub struct GovernanceDriftFacade<'a> {
    pub(crate) catalog: &'a Arc<CatalogService>,
    pub(crate) governance: ArchitectureGovernanceService,
    pub(crate) iac: &'a IacService,
    pub(crate) simulation: &'a SimulationService,
    pub(crate) drift_config: DriftCoordinatorConfig<'a>,
    pub(crate) workspace_iac_reader: &'a dyn WorkspaceIacReader,
    pub(crate) cloud_governance: Option<&'a dyn CloudGovernancePort>,
    pub(crate) workspace_iac_writer: &'a dyn p2a_ports::WorkspaceIacWriter,
    pub(crate) waivers: WaiverService,
    pub(crate) pricing_snapshot: Option<BulkPricingSnapshotData>,
}

impl std::fmt::Debug for GovernanceDriftFacade<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GovernanceDriftFacade").finish()
    }
}

fn unconfigured_live_governance_report(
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
    pub fn reports(&self) -> GovernanceReportService {
        GovernanceReportService::new()
    }

    pub fn waivers(&self) -> &WaiverService {
        &self.waivers
    }

    pub fn drift_sync(&self) -> DriftSyncCoordinator<'a> {
        DriftSyncCoordinator::from_config(self.drift_config.clone())
    }

    pub fn review_document_with_budget_policy(
        &self,
        req: ReviewDocumentRequest<'_>,
    ) -> Result<ArchitectureReviewBundle, ApplicationError> {
        let snap = self.catalog.snapshot();
        let snapshot = self
            .pricing_snapshot
            .as_ref()
            .filter(|snapshot| !snapshot.content_hash.trim().is_empty());
        self.governance
            .review_document_with_catalog_and_pricing_snapshot(&snap, req, snapshot)
    }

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

    pub fn preview_patch_guardrails_with_budget_policy(
        &self,
        current_doc: &ArchitectureDocument,
        patch: &TopologyPatch,
        policy_budget_usd: Option<f64>,
        request_budget_usd: Option<f64>,
        waivers: Vec<PolicyWaiver>,
        now_epoch_secs: u64,
    ) -> Result<PatchGuardrailPreview, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.governance.preview_patch_guardrails_with_catalog(
            &snap,
            PreviewPatchGuardrailsRequest {
                current_doc,
                patch,
                policy_budget_usd,
                request_budget_usd,
                waivers,
                now_epoch_secs,
            },
        )
    }

    pub fn preview_finding_autofix_with_budget_policy(
        &self,
        req: FindingAutoFixRequest<'_>,
    ) -> Result<FindingAutoFixPreview, ApplicationError> {
        self.governance
            .preview_finding_autofix_with_budget_policy(req)
    }

    pub fn preview_finding_autofix_with_live_catalog(
        &self,
        doc: &ArchitectureDocument,
        finding_id: &str,
        policy_budget_usd: Option<f64>,
        request_budget_usd: Option<f64>,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<FindingAutoFixPreview, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.governance
            .preview_finding_autofix_with_budget_policy(FindingAutoFixRequest {
                doc,
                registry: &snap,
                finding_id,
                policy_budget_usd,
                request_budget_usd,
                now_epoch_secs,
                cancel,
            })
    }

    pub fn list_workspace_iac_files(&self) -> Result<Vec<WorkspaceIacFileEntry>, ApplicationError> {
        self.workspace_iac_reader
            .list_iac_files(200, 6)
            .map_err(ApplicationError::Port)
    }

    pub fn read_workspace_iac_file(
        &self,
        rel_path: &str,
        max_bytes: usize,
    ) -> Result<String, ApplicationError> {
        self.workspace_iac_reader
            .read_bounded_iac_file(rel_path, max_bytes)
            .map_err(ApplicationError::Port)
    }

    pub fn compare_drift_from_workspace_path(
        &self,
        req: &DriftComparePathRequest,
    ) -> Result<DriftComparePathOutcome, ApplicationError> {
        self.drift_sync()
            .compare_drift_from_workspace_path(self.workspace_iac_reader, req)
    }

    pub fn compare_drift_directional_from_workspace_path(
        &self,
        req: &DriftCompareDirectionalRequest,
    ) -> Result<DriftComparePathOutcome, ApplicationError> {
        self.drift_sync()
            .compare_drift_directional_from_workspace_path(self.workspace_iac_reader, req)
    }

    pub fn create_web_drift_comparison_proposal(
        &self,
        req: &WebDriftCompareRequest,
    ) -> Result<WebDriftCompareOutcome, ApplicationError> {
        self.drift_sync().create_web_drift_comparison_proposal(req)
    }

    pub fn compare_drift_with_preview_diagram(
        &self,
        req: WebDriftCompareRequest,
    ) -> Result<WebDriftCompareOutcome, ApplicationError> {
        self.drift_sync().compare_drift_with_preview_diagram(req)
    }

    pub fn apply_drift_sync(
        &self,
        req: &DriftSyncApplyRequest,
    ) -> Result<DriftSyncApplyOutcome, ApplicationError> {
        self.drift_sync().apply_drift_sync(
            self.workspace_iac_reader,
            self.workspace_iac_writer,
            req,
        )
    }

    pub fn recover_drift_sync_intents(
        &self,
        now_epoch_secs: u64,
        limit: usize,
    ) -> Result<DriftRecoveryOutcome, ApplicationError> {
        self.drift_sync().recover_drift_sync_intents(
            self.workspace_iac_reader,
            now_epoch_secs,
            limit,
        )
    }

    pub fn generate_iac_bundle(
        &self,
        doc: &ArchitectureDocument,
        page_id: Option<&str>,
        format: IacTargetFormat,
        validator_options: ValidatorOptions,
    ) -> Result<TerraformBundle, ApplicationError> {
        self.iac
            .generate_iac_bundle(doc, page_id, format, validator_options)
    }

    pub fn validate_hcl_offline(&self, files: &BTreeMap<String, String>) -> HclValidationReport {
        self.iac.validate_hcl_offline(files)
    }

    pub fn import_iac_preview(
        &self,
        source_kind: &str,
        source_id: &str,
        content: &str,
    ) -> Result<IacImportPreview, ApplicationError> {
        self.iac.import_iac_preview(source_kind, source_id, content)
    }

    pub fn compare_diagram_against_iac(
        &self,
        diagram_doc: &ArchitectureDocument,
        source_kind: &str,
        source_id: &str,
        content: &str,
        policy: SourceOfTruthPolicy,
        observed_at: &str,
    ) -> Result<SourceComparisonBundle, ApplicationError> {
        self.governance.compare_diagram_against_iac(
            diagram_doc,
            source_kind,
            source_id,
            content,
            policy,
            observed_at,
        )
    }

    pub fn compare_diagram_against_iac_with_actor(
        &self,
        diagram_doc: &ArchitectureDocument,
        source_spec: (&str, &str, &str),
        policy: SourceOfTruthPolicy,
        observed_at: &str,
        actor: PatchActor,
    ) -> Result<SourceComparisonBundle, ApplicationError> {
        let (source_kind, source_id, content) = source_spec;
        self.governance
            .compare_diagram_against_iac_with_actor(CompareDiagramIacRequest {
                diagram_doc,
                source_kind,
                source_id,
                content,
                policy,
                observed_at,
                actor,
            })
    }

    pub fn validate_hcl_with_sandbox_with_plugin_dir(
        &self,
        files: &BTreeMap<String, String>,
        plugin_dir: Option<&str>,
        cli_override: Option<&dyn IacCliValidatorPort>,
        cancel: &dyn CancellationCheck,
    ) -> Result<SandboxHclValidationResult, ApplicationError> {
        self.iac
            .validate_hcl_with_sandbox_with_plugin_dir(files, plugin_dir, cli_override, cancel)
    }

    pub fn simulate_architecture(
        &self,
        doc: &ArchitectureDocument,
        config: &SimulationConfig,
        validator_options: ValidatorOptions,
        cancel: &dyn CancellationCheck,
    ) -> Result<SimulationOutcome, ApplicationError> {
        self.simulation
            .simulate_architecture(doc, config, validator_options, cancel)
    }
}
