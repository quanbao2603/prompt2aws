//! Cohesive facade getters & narrow sub-service accessors exposed by [`AppServices`].

use std::sync::Arc;

use super::{AppServices, PureAppServices};
use crate::ai_service::approval_tokens::ApprovalTokenService;
use crate::catalog_service::CatalogAdminService;
use crate::facades::{
    AiArchitectFacade, AuthModelFacade, CloudPricingFacade, DocumentCommands, DocumentQueries,
    GovernanceDriftFacade, PageCommands, ProposalWorkflowFacade, RenderExportFacade,
    VersionHistoryFacade, WorkspacePolicyFacade,
};
use crate::governance_service::governance_report::GovernanceReportService;
use crate::governance_service::waivers::WaiverService;
use crate::render_export::LruLayoutCache;
use crate::runtime_runs::drift_sync::DriftSyncCoordinator;
use crate::runtime_runs::{
    ProposalDecisionService, ProposalDispatchService, ProposalPreviewService,
    RuntimeRunRecordService,
};
use crate::workspace_policy::audit_trail::AuditTrailService;
use crate::workspace_policy::runtime_descriptor::RuntimeHandoffService;
use crate::workspace_policy::workspace_watch::WorkspaceChangeWatchService;
use crate::workspace_policy::WorkspacePolicyService;
use crate::workspace_service::proposals::document_import::DocumentImportService;
use crate::workspace_service::AiLongSpecRunCoordinator;

impl AppServices {
    pub fn document_commands(&self) -> DocumentCommands<'_> {
        DocumentCommands {
            catalog: &self.catalog,
            samples: &self.samples,
            doc_reads: self.doc_reads.as_ref(),
            doc_writes: self.doc_writes.as_ref(),
            history_cursor: self.history_cursor.as_ref(),
            versions: self.versions.as_ref(),
            audit: self.audit.as_ref(),
            policy: self.policy.as_ref(),
            approval_verifier: self.approval_verifier.as_ref(),
            workspace_lease: self.workspace_lease.as_ref(),
            entropy: self.entropy.as_ref(),
            audit_seq: &self.audit_seq,
        }
    }

    pub fn document_queries(&self) -> DocumentQueries<'_> {
        DocumentQueries {
            catalog: &self.catalog,
            validator: &self.validator,
            doc_reads: self.doc_reads.as_ref(),
            watermark: self.watermark.as_ref(),
        }
    }

    pub fn page_commands(&self) -> PageCommands<'_> {
        PageCommands {
            catalog: &self.catalog,
            doc_reads: self.doc_reads.as_ref(),
            doc_writes: self.doc_writes.as_ref(),
            history_cursor: self.history_cursor.as_ref(),
            versions: self.versions.as_ref(),
            audit: self.audit.as_ref(),
            policy: self.policy.as_ref(),
            approval_verifier: self.approval_verifier.as_ref(),
            workspace_lease: self.workspace_lease.as_ref(),
            entropy: self.entropy.as_ref(),
            audit_seq: &self.audit_seq,
        }
    }

    pub fn version_history(&self) -> VersionHistoryFacade<'_> {
        VersionHistoryFacade {
            catalog: &self.catalog,
            doc_reads: self.doc_reads.as_ref(),
            doc_writes: self.doc_writes.as_ref(),
            history_cursor: self.history_cursor.as_ref(),
            versions: self.versions.as_ref(),
            audit: self.audit.as_ref(),
            policy: self.policy.as_ref(),
            approval_verifier: self.approval_verifier.as_ref(),
            workspace_lease: self.workspace_lease.as_ref(),
            entropy: self.entropy.as_ref(),
            audit_seq: &self.audit_seq,
        }
    }

    pub fn proposal_workflow(&self) -> ProposalWorkflowFacade<'_> {
        ProposalWorkflowFacade {
            runtime: self.proposal_config(),
            workspace_iac_reader: self.workspace_iac_reader.as_ref(),
            workspace_iac_writer: self.workspace_iac_writer.as_ref(),
            runtime_descriptor_store: self.runtime_descriptor_store.as_ref(),
        }
    }

    pub fn ai_architect(&self) -> AiArchitectFacade<'_> {
        AiArchitectFacade {
            catalog: &self.catalog,
            models: &self.models,
            proposal_lifecycle: &self.proposal_lifecycle,
            doc_reads: self.doc_reads.as_ref(),
            doc_writes: self.doc_writes.as_ref(),
            history_cursor: self.history_cursor.as_ref(),
            versions: self.versions.as_ref(),
            audit: self.audit.as_ref(),
            chat_history: self.chat_history.as_ref(),
            policy: self.policy.as_ref(),
            approval_verifier: self.approval_verifier.as_ref(),
            workspace_lease: self.workspace_lease.as_ref(),
            entropy: self.entropy.as_ref(),
            audit_seq: &self.audit_seq,
        }
    }

    pub fn render_export(&self) -> RenderExportFacade<'_> {
        RenderExportFacade {
            catalog: &self.catalog,
            iac: &self.iac,
            layout_cache: &self.layout_cache,
        }
    }

    pub fn governance_drift(&self) -> GovernanceDriftFacade<'_> {
        GovernanceDriftFacade {
            catalog: &self.catalog,
            governance: self.governance,
            iac: &self.iac,
            simulation: &self.simulation,
            drift_config: self.drift_config(),
            workspace_iac_reader: self.workspace_iac_reader.as_ref(),
            cloud_governance: self.cloud_governance.as_deref(),
            workspace_iac_writer: self.workspace_iac_writer.as_ref(),
            waivers: self.waivers(),
            pricing_bulk_sync: self.pricing_bulk_sync.as_ref(),
        }
    }

    pub fn cloud_pricing(&self) -> CloudPricingFacade<'_> {
        CloudPricingFacade {
            catalog: &self.catalog,
            pricing: self.pricing,
            cloud_discovery_factory: self.cloud_discovery_factory.as_ref(),
            aws_sso_auth: self.aws_sso_auth.as_ref(),
            aws_profiles: self.aws_profiles.as_ref(),
            endpoint_validator: self.endpoint_validator.as_ref(),
            cloud_pricing: self.cloud_pricing.as_ref(),
            cloud_pricing_factory: self.cloud_pricing_factory.as_ref(),
            pricing_bulk_sync: self.pricing_bulk_sync.as_ref(),
            pricing_quote_cache: self.pricing_quote_cache.as_ref(),
            clock: self.clock.as_ref(),
            cloud_logs: self.cloud_logs.as_ref(),
            simulation: &self.simulation,
            ministack_sandbox: self.ministack_sandbox.as_ref(),
        }
    }

    pub fn auth_model(&self) -> AuthModelFacade<'_> {
        AuthModelFacade {
            models: &self.models,
            secret_reader: self.secret_reader.as_ref(),
            secret_writer: self.secret_writer.as_ref(),
            entropy: self.entropy.as_ref(),
        }
    }

    pub fn workspace_policy(&self) -> WorkspacePolicyFacade<'_> {
        WorkspacePolicyFacade {
            policy: self.policy.as_ref(),
            audit_trail: &self.audit_trail,
            catalog: &self.catalog,
            workspace_files: self.workspace_files.as_ref(),
            waivers: self.waivers(),
            catalog_archive_sync: self.catalog_archive_sync.as_ref(),
            release_update: self.release_update.as_ref(),
            workspace_lease: Some(&self.workspace_lease),
            clock: Some(&self.clock),
        }
    }

    pub fn runtime_run_records(&self) -> RuntimeRunRecordService {
        RuntimeRunRecordService::from_config(self.proposal_config())
    }

    pub fn proposal_previews(&self) -> ProposalPreviewService {
        ProposalPreviewService::from_config(self.proposal_config())
    }

    pub fn proposal_dispatch(&self) -> ProposalDispatchService {
        ProposalDispatchService::from_config(self.proposal_config())
    }

    pub fn proposal_decisions(&self) -> ProposalDecisionService {
        ProposalDecisionService::from_config(self.proposal_config())
    }

    pub fn long_spec_runs(&self) -> AiLongSpecRunCoordinator<'_> {
        self.ai_architect().long_spec_runs()
    }

    pub fn drift_sync(&self) -> DriftSyncCoordinator<'_> {
        self.governance_drift().drift_sync()
    }

    pub fn catalog_admin(&self) -> CatalogAdminService {
        CatalogAdminService::new(Arc::clone(&self.catalog), self.catalog_archive_sync.clone())
    }

    pub fn governance_reports(&self) -> GovernanceReportService {
        GovernanceReportService::new()
    }

    pub fn waivers(&self) -> WaiverService {
        WaiverService::new(
            self.workspace_waivers.clone(),
            self.workspace_files.clone(),
            Arc::clone(&self.entropy),
            Arc::clone(&self.audit_trail),
        )
        .with_workspace_lease(Arc::clone(&self.workspace_lease))
    }

    pub fn runtime_handoff(&self) -> RuntimeHandoffService {
        RuntimeHandoffService::new(self.runtime_descriptor_store.clone())
    }

    pub fn workspace_watch(&self) -> Option<WorkspaceChangeWatchService> {
        self.watermark
            .as_ref()
            .map(|w| WorkspaceChangeWatchService::new(Arc::clone(w)))
    }

    pub fn workspace_policy_service(&self) -> WorkspacePolicyService {
        WorkspacePolicyService::new()
    }

    pub fn document_import(&self) -> DocumentImportService {
        DocumentImportService::new(Arc::clone(&self.catalog))
    }

    pub fn layout_cache(&self) -> &Arc<LruLayoutCache> {
        &self.layout_cache
    }

    pub fn approval_tokens(&self) -> &Arc<ApprovalTokenService> {
        &self.approval_tokens
    }

    pub fn audit_trail(&self) -> &Arc<AuditTrailService> {
        &self.audit_trail
    }

    /// Returns the pure offline subset of services (no persistence, network, or secret stores).
    pub fn pure(&self) -> PureAppServices {
        PureAppServices {
            catalog: Arc::clone(&self.catalog),
            validator: Arc::clone(&self.validator),
            iac: Arc::clone(&self.iac),
            simulation: Arc::clone(&self.simulation),
            governance: self.governance,
            pricing: self.pricing,
            samples: Arc::clone(&self.samples),
            layout_cache: Arc::clone(&self.layout_cache),
        }
    }
}
