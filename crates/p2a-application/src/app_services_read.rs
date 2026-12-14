//! Read-only & options-aware `AppServices` helper facades (split from `app_services.rs`
//! to obey Gate 9 LOC limits).

use p2a_ai::AiProgressSink;
use p2a_ports::{AiProviderPort, CancellationCheck, CloudPricingPort, PortError};
use p2a_schema::ArchitectureDocument;

use crate::ai_service::{AiArchitectureService, DistillSpecRequest, DistillSpecResponse};
use crate::app_services::AppServices;
use crate::pricing_service::{CostDeltaReport, OnlinePricingOutcome, PricingEstimateOptions};
use crate::{
    ApplicationError, DocumentExportRequest, DocumentExportResult, ExportArchitectureRequest,
    ExportArchitectureResult, ExportArchitectureService, NoIconAssets,
};

impl AppServices {
    /// Exports a single page via `ExportArchitectureService`, rejecting explicit non-PNG
    /// `scale != 1.0` (`SPEC.md §3.7`).
    pub fn export_architecture_with_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        explicit_scale: Option<f32>,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ExportArchitectureService::new(&snap).export_with_explicit_scale(
            doc,
            request,
            explicit_scale,
            &NoIconAssets,
            cancel,
        )
    }

    /// Exports `doc` as canonical YAML/JSON or multi-page Draw.io XML while enforcing the shared
    /// non-PNG `scale == 1.0` and default-theme guards (`SPEC.md §3.7`).
    pub fn export_document_with_scale(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        scale: f32,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ExportArchitectureService::new(&snap)
            .export_document_with_scale(doc, request, scale, cancel)
    }

    /// Computes options-aware before/after cost delta (`--page`, `--what-if`, `--region`).
    pub fn compute_pricing_delta_with_options(
        &self,
        before_doc: &ArchitectureDocument,
        proposed_doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
    ) -> Result<CostDeltaReport, ApplicationError> {
        self.pricing
            .compute_delta_with_options(before_doc, proposed_doc, options)
    }

    /// Estimates online pricing while rejecting unsupported `--page` or `--what-if` overrides.
    pub async fn estimate_online_cost_with_options(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
        pricing_port: &dyn CloudPricingPort,
        cancel: &dyn CancellationCheck,
    ) -> Result<OnlinePricingOutcome, ApplicationError> {
        self.pricing
            .estimate_online_cost_with_options(doc, options, pricing_port, cancel)
            .await
    }

    /// Returns the O(1) WAL/SQLite change watermark `(external_data_version, local_write_epoch)`
    /// without scanning tables (`M-P1-4`), failing cleanly if no watermark port is wired.
    pub fn workspace_change_watermark(&self) -> Result<(u64, u64), ApplicationError> {
        let port = self.watermark.as_ref().ok_or_else(|| {
            ApplicationError::Port(PortError::not_supported(
                "workspace change watermark port is not configured",
            ))
        })?;
        port.workspace_change_watermark()
            .map_err(ApplicationError::Port)
    }

    /// Distills a raw specification into a concise Markdown Architecture Brief read-only (`Wave U8 / P1-5`).
    pub async fn distill_spec_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        req: &DistillSpecRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<DistillSpecResponse, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy.as_ref())
            .distill_spec_with_progress(provider, req, cancel, progress)
            .await
    }
}
