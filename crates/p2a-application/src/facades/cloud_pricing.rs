//! Narrow cloud discovery, AWS profiles, offline/online pricing, logs, and URL validation facade (`S2-2`, `S2-4`).

use std::sync::Arc;

use p2a_ports::cloud::{AvailableAwsProfiles, AwsProfileDiscoveryPort};
use p2a_ports::{
    BoxFuture, CancellationCheck, CloudDiscoveryFactoryPort, CloudDiscoveryTargetInfo,
    CloudDiscoveryTargetRequest, CloudLogsPort, CloudPricingPort as OutboundCloudPricingPort,
    DiscoveryRequest, EndpointUrlValidatorPort, LogQueryRequest, LogQueryResponse, PortError,
    PortErrorCategory,
};
use p2a_schema::ArchitectureDocument;

use crate::catalog_service::CatalogService;
use crate::cloud_service::{CloudDiscoveryService, DiscoveryPreview};
use crate::pricing_service::{
    CostDeltaReport, OnlinePricingOutcome, PricingEstimateOptions, PricingReport, PricingService,
};
use crate::ApplicationError;

/// Narrow inbound port for cloud discovery, AWS profiles, pricing, logs, and endpoint validation (`S2-2`, `S2-4`).
pub trait CloudPricingPort {
    fn list_aws_profiles(&self) -> AvailableAwsProfiles;
    fn discovery_targets(&self) -> Vec<CloudDiscoveryTargetInfo>;
    fn validate_loopback_http_endpoint(&self, raw: &str) -> Result<String, ApplicationError>;
    fn has_cloud_pricing(&self) -> bool;
    fn has_cloud_logs(&self) -> bool;

    fn discover_cloud_preview<'a>(
        &'a self,
        target_req: &'a CloudDiscoveryTargetRequest,
        discovery_req: DiscoveryRequest,
        existing_doc: Option<&'a ArchitectureDocument>,
        document_id: &'a str,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<DiscoveryPreview, ApplicationError>>;

    fn estimate_offline_with_options(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
    ) -> Result<PricingReport, ApplicationError>;

    fn compute_pricing_delta_with_options(
        &self,
        before_doc: &ArchitectureDocument,
        proposed_doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
    ) -> Result<CostDeltaReport, ApplicationError>;

    fn estimate_online_cost<'a>(
        &'a self,
        doc: &'a ArchitectureDocument,
        options: &'a PricingEstimateOptions,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<OnlinePricingOutcome, ApplicationError>>;

    fn read_cloud_logs<'a>(
        &'a self,
        request: LogQueryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<LogQueryResponse, ApplicationError>>;
}

/// Cohesive facade for cloud discovery, AWS profiles, offline/online pricing, logs, and URL validation (`S2-2`, `S2-4`).
#[derive(Clone)]
pub struct CloudPricingFacade<'a> {
    pub(crate) catalog: &'a Arc<CatalogService>,
    pub(crate) pricing: PricingService,
    pub(crate) cloud_discovery_factory: &'a dyn CloudDiscoveryFactoryPort,
    pub(crate) aws_profiles: &'a dyn AwsProfileDiscoveryPort,
    pub(crate) endpoint_validator: &'a dyn EndpointUrlValidatorPort,
    pub(crate) cloud_pricing: Option<&'a Arc<dyn OutboundCloudPricingPort>>,
    pub(crate) cloud_logs: Option<&'a Arc<dyn CloudLogsPort>>,
}

impl std::fmt::Debug for CloudPricingFacade<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudPricingFacade").finish()
    }
}

impl CloudPricingFacade<'_> {
    pub fn list_aws_profiles(&self) -> AvailableAwsProfiles {
        self.aws_profiles.list_available_profiles()
    }

    pub fn discovery_targets(&self) -> Vec<CloudDiscoveryTargetInfo> {
        self.cloud_discovery_factory.supported_targets()
    }

    /// Validates a loopback HTTP endpoint strictly via the injected [`EndpointUrlValidatorPort`] (`S2-4`).
    pub fn validate_loopback_http_endpoint(&self, raw: &str) -> Result<String, ApplicationError> {
        self.endpoint_validator
            .normalize_and_validate_endpoint("loopback_http", raw)
            .map_err(|err| match err.category {
                PortErrorCategory::InvalidInput => ApplicationError::InvalidInput {
                    code: "INVALID_URL",
                    message: err.message,
                },
                PortErrorCategory::PolicyDenied => ApplicationError::Security(
                    p2a_security_core::SecurityError::new("POLICY_DENIED", err.message),
                ),
                _ => ApplicationError::Port(err),
            })
    }

    pub fn has_cloud_pricing(&self) -> bool {
        self.cloud_pricing.is_some()
    }

    pub fn has_cloud_logs(&self) -> bool {
        self.cloud_logs.is_some()
    }

    pub async fn discover_cloud_preview(
        &self,
        target_req: &CloudDiscoveryTargetRequest,
        discovery_req: DiscoveryRequest,
        existing_doc: Option<&ArchitectureDocument>,
        document_id: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<DiscoveryPreview, ApplicationError> {
        let adapter = self
            .cloud_discovery_factory
            .build_discovery(target_req)
            .map_err(ApplicationError::Port)?;
        let snap = self.catalog.snapshot();
        CloudDiscoveryService::new(&snap)
            .discover_preview(
                adapter.as_ref(),
                discovery_req,
                existing_doc,
                document_id,
                cancel,
            )
            .await
    }

    pub fn estimate_offline_with_options(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
    ) -> Result<PricingReport, ApplicationError> {
        self.pricing.estimate_offline_with_options(doc, options)
    }

    pub fn compute_pricing_delta_with_options(
        &self,
        before_doc: &ArchitectureDocument,
        proposed_doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
    ) -> Result<CostDeltaReport, ApplicationError> {
        self.pricing
            .compute_delta_with_options(before_doc, proposed_doc, options)
    }

    pub async fn estimate_online_cost(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
        cancel: &dyn CancellationCheck,
    ) -> Result<OnlinePricingOutcome, ApplicationError> {
        let port = self.cloud_pricing.ok_or_else(|| {
            ApplicationError::Port(PortError::capability_disabled(
                "online AWS pricing capability is disabled or unconfigured in this runtime",
            ))
        })?;
        self.pricing
            .estimate_online_cost_with_options(doc, options, port.as_ref(), cancel)
            .await
    }

    pub async fn estimate_online_cost_with_port(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
        pricing_port: &dyn OutboundCloudPricingPort,
        cancel: &dyn CancellationCheck,
    ) -> Result<OnlinePricingOutcome, ApplicationError> {
        self.pricing
            .estimate_online_cost_with_options(doc, options, pricing_port, cancel)
            .await
    }

    pub async fn read_cloud_logs(
        &self,
        request: LogQueryRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<LogQueryResponse, ApplicationError> {
        let port = self.cloud_logs.ok_or_else(|| {
            ApplicationError::Port(PortError::capability_disabled(
                "cloud logs capability is disabled or unconfigured in this runtime",
            ))
        })?;
        let snap = self.catalog.snapshot();
        CloudDiscoveryService::new(&snap)
            .read_logs(port.as_ref(), request, cancel)
            .await
    }
}

impl CloudPricingPort for CloudPricingFacade<'_> {
    fn list_aws_profiles(&self) -> AvailableAwsProfiles {
        Self::list_aws_profiles(self)
    }

    fn discovery_targets(&self) -> Vec<CloudDiscoveryTargetInfo> {
        Self::discovery_targets(self)
    }

    fn validate_loopback_http_endpoint(&self, raw: &str) -> Result<String, ApplicationError> {
        Self::validate_loopback_http_endpoint(self, raw)
    }

    fn has_cloud_pricing(&self) -> bool {
        Self::has_cloud_pricing(self)
    }

    fn has_cloud_logs(&self) -> bool {
        Self::has_cloud_logs(self)
    }

    fn discover_cloud_preview<'a>(
        &'a self,
        target_req: &'a CloudDiscoveryTargetRequest,
        discovery_req: DiscoveryRequest,
        existing_doc: Option<&'a ArchitectureDocument>,
        document_id: &'a str,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<DiscoveryPreview, ApplicationError>> {
        Box::pin(Self::discover_cloud_preview(
            self,
            target_req,
            discovery_req,
            existing_doc,
            document_id,
            cancel,
        ))
    }

    fn estimate_offline_with_options(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
    ) -> Result<PricingReport, ApplicationError> {
        Self::estimate_offline_with_options(self, doc, options)
    }

    fn compute_pricing_delta_with_options(
        &self,
        before_doc: &ArchitectureDocument,
        proposed_doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
    ) -> Result<CostDeltaReport, ApplicationError> {
        Self::compute_pricing_delta_with_options(self, before_doc, proposed_doc, options)
    }

    fn estimate_online_cost<'a>(
        &'a self,
        doc: &'a ArchitectureDocument,
        options: &'a PricingEstimateOptions,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<OnlinePricingOutcome, ApplicationError>> {
        Box::pin(Self::estimate_online_cost(self, doc, options, cancel))
    }

    fn read_cloud_logs<'a>(
        &'a self,
        request: LogQueryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<LogQueryResponse, ApplicationError>> {
        Box::pin(Self::read_cloud_logs(self, request, cancel))
    }
}
