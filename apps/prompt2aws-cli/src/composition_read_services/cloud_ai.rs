//! Cloud pricing, MiniStack sandbox, discovery, and AI generation methods for [`super::CliReadServices`].

use std::sync::Arc;

use p2a_ai::AiProgressSink;
use p2a_application::{
    AiProposalPreview, ApplicationError, AskArchitectureRequest, AskArchitectureResponse,
    CostDeltaReport, DiscoveryPreview, DistillSpecRequest, DistillSpecResponse,
    GenerateTopologyRequest, MiniStackPlanReport, OnlinePricingOutcome, PricingEstimateOptions,
};
use p2a_ports::cloud::AvailableAwsProfiles;
use p2a_ports::{
    AiDeltaSink, AiProviderPort, CancellationCheck, CloudDiscoveryTargetRequest, DiscoveryRequest,
};
use p2a_schema::ArchitectureDocument;

use super::CliReadServices;

impl CliReadServices<'_> {
    pub fn plan_ministack_sandbox(
        &self,
        doc: &ArchitectureDocument,
        page_id: Option<&str>,
    ) -> Result<MiniStackPlanReport, ApplicationError> {
        self.0.cloud_pricing().plan_ministack_sandbox(doc, page_id)
    }

    pub fn compute_pricing_delta_with_options(
        &self,
        before_doc: &ArchitectureDocument,
        proposed_doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
    ) -> Result<CostDeltaReport, ApplicationError> {
        self.0
            .cloud_pricing()
            .compute_pricing_delta_with_options(before_doc, proposed_doc, options)
    }

    pub fn has_cloud_pricing(&self) -> bool {
        self.0.cloud_pricing().has_cloud_pricing()
    }

    pub async fn estimate_online_cost_with_profile(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
        profile: Option<&str>,
        cancel: &dyn CancellationCheck,
    ) -> Result<OnlinePricingOutcome, ApplicationError> {
        self.0
            .cloud_pricing()
            .estimate_online_cost_with_profile(doc, options, profile.map(str::to_string), cancel)
            .await
    }

    pub async fn sync_official_bulk_pricing(
        &self,
        request: p2a_ports::BulkPricingSyncRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<p2a_ports::BulkPricingSyncResult, ApplicationError> {
        self.0
            .cloud_pricing()
            .sync_official_bulk_pricing(request, cancel)
            .await
    }

    pub fn list_aws_profiles(&self) -> AvailableAwsProfiles {
        self.0.cloud_pricing().list_aws_profiles()
    }

    pub fn validate_loopback_http_endpoint(&self, raw: &str) -> Result<String, ApplicationError> {
        self.0.cloud_pricing().validate_loopback_http_endpoint(raw)
    }

    pub async fn discover_cloud_preview(
        &self,
        target_req: &CloudDiscoveryTargetRequest,
        discovery_req: DiscoveryRequest,
        existing_doc: Option<&ArchitectureDocument>,
        document_id: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<DiscoveryPreview, ApplicationError> {
        self.0
            .cloud_pricing()
            .discover_cloud_preview(target_req, discovery_req, existing_doc, document_id, cancel)
            .await
    }

    pub async fn generate_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        req: &GenerateTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        self.0
            .ai_architect()
            .generate_topology_with_progress(provider, req, cancel, progress)
            .await
    }

    pub async fn distill_spec_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        req: &DistillSpecRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<DistillSpecResponse, ApplicationError> {
        self.0
            .ai_architect()
            .distill_spec_with_progress(provider, req, cancel, progress)
            .await
    }

    pub async fn ask_architecture_question_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &AskArchitectureRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
        delta_sink: Option<Arc<dyn AiDeltaSink>>,
    ) -> Result<AskArchitectureResponse, ApplicationError> {
        self.0
            .ai_architect()
            .ask_architecture_question_with_progress(
                provider, base_doc, req, cancel, progress, delta_sink,
            )
            .await
    }
}
