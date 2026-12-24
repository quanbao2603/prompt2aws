//! Narrow cloud discovery, AWS profiles, offline/online pricing, logs, and URL validation facade (`S2-2`, `S2-4`).

use std::sync::Arc;

use p2a_ports::cloud::{AvailableAwsProfiles, AwsProfileDiscoveryPort};
use p2a_ports::{
    AwsSsoAuthPort, BoxFuture, BulkPricingSyncRequest, BulkPricingSyncResult, CancellationCheck,
    ClockPort, CloudDiscoveryFactoryPort, CloudDiscoveryTargetInfo, CloudDiscoveryTargetRequest,
    CloudLogsPort, CloudPricingFactoryPort, CloudPricingPort as OutboundCloudPricingPort,
    CloudPricingTargetRequest, DiscoveryRequest, EndpointUrlValidatorPort, LogQueryRequest,
    LogQueryResponse, MiniStackSandboxPort, PortError, PortErrorCategory, PricingBulkSyncPort,
    PricingQuoteCachePort,
};
use p2a_schema::ArchitectureDocument;

use crate::catalog_service::CatalogService;
use crate::cloud_service::{CloudDiscoveryService, DiscoveryPreview};
use crate::pricing_service::{
    catalog_metadata, sync_plan, CostDeltaReport, OnlinePricingOutcome, OnlineQuoteContext,
    PricingCatalogMetadata, PricingEstimateOptions, PricingReport, PricingService,
    OFFLINE_PRICE_TTL_DAYS,
};
use crate::render_export::simulation_service::SimulationService;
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
    pub(crate) aws_sso_auth: Option<&'a Arc<dyn AwsSsoAuthPort>>,
    pub(crate) aws_profiles: &'a dyn AwsProfileDiscoveryPort,
    pub(crate) endpoint_validator: &'a dyn EndpointUrlValidatorPort,
    pub(crate) cloud_pricing: Option<&'a Arc<dyn OutboundCloudPricingPort>>,
    pub(crate) cloud_pricing_factory: Option<&'a Arc<dyn CloudPricingFactoryPort>>,
    pub(crate) pricing_bulk_sync: Option<&'a Arc<dyn PricingBulkSyncPort>>,
    pub(crate) pricing_quote_cache: Option<&'a Arc<dyn PricingQuoteCachePort>>,
    pub(crate) clock: &'a dyn ClockPort,
    pub(crate) cloud_logs: Option<&'a Arc<dyn CloudLogsPort>>,
    pub(crate) simulation: &'a Arc<SimulationService>,
    pub(crate) ministack_sandbox: Option<&'a Arc<dyn MiniStackSandboxPort>>,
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
        self.cloud_pricing.is_some() || self.cloud_pricing_factory.is_some_and(|f| f.is_available())
    }

    pub fn has_cloud_logs(&self) -> bool {
        self.cloud_logs.is_some()
    }

    fn load_verified_bulk_snapshot(&self) -> Option<p2a_ports::BulkPricingSnapshotData> {
        self.pricing_bulk_sync
            .and_then(|sync| sync.load_cached_snapshot().ok().flatten())
    }

    /// Online pricing supporting per-request AWS profile, SQLite v9 quote cache, and bulk snapshot offline baseline.
    pub async fn estimate_online_cost_with_profile(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
        profile: Option<String>,
        cancel: &dyn CancellationCheck,
    ) -> Result<OnlinePricingOutcome, ApplicationError> {
        let region = options
            .region
            .clone()
            .unwrap_or_else(|| "us-east-1".to_string());
        let dynamic_port: Option<Arc<dyn OutboundCloudPricingPort>> = match (
            profile.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            self.cloud_pricing_factory,
        ) {
            (Some(_), Some(factory)) => {
                let req = CloudPricingTargetRequest::new(region, profile);
                Some(
                    factory
                        .build_pricing(&req)
                        .map_err(ApplicationError::Port)?,
                )
            }
            (None, Some(factory)) if self.cloud_pricing.is_none() && factory.is_available() => {
                let req = CloudPricingTargetRequest::new(region, None);
                Some(
                    factory
                        .build_pricing(&req)
                        .map_err(ApplicationError::Port)?,
                )
            }
            _ => None,
        };
        let port_ref: &dyn OutboundCloudPricingPort =
            match (dynamic_port.as_ref(), self.cloud_pricing) {
                (Some(dyn_port), _) => dyn_port.as_ref(),
                (None, Some(static_port)) => static_port.as_ref(),
                (None, None) => {
                    return Err(ApplicationError::Port(PortError::capability_disabled(
                        "online AWS pricing capability is disabled or unconfigured in this runtime",
                    )));
                }
            };
        let snapshot = self.load_verified_bulk_snapshot();
        let ctx = OnlineQuoteContext {
            cache: self.pricing_quote_cache.map(|c| c.as_ref()),
            clock: Some(self.clock),
            bulk_snapshot: snapshot.as_ref(),
        };
        crate::pricing_service::estimate_online_cost_with_context(
            doc, options, port_ref, &ctx, cancel,
        )
        .await
    }

    pub fn aws_service_codes_for_document(&self, doc: &ArchitectureDocument) -> Vec<String> {
        crate::pricing_service::aws_service_codes_for_document(doc)
    }

    pub async fn sync_official_bulk_pricing(
        &self,
        request: BulkPricingSyncRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<BulkPricingSyncResult, ApplicationError> {
        let port = self.pricing_bulk_sync.ok_or_else(|| {
            ApplicationError::Port(PortError::capability_disabled(
                "AWS bulk pricing sync capability is disabled or unconfigured in this runtime",
            ))
        })?;
        port.sync_official_bulk_prices(request, cancel)
            .await
            .map_err(ApplicationError::Port)
    }

    /// Non-blocking auto-sync entry: skips network I/O when the verified snapshot is fresh
    /// (<= `OFFLINE_PRICE_TTL_DAYS`) and already covers every requested `(region, service)`.
    /// `document_scoped_empty` means the document has no billable AWS services (0 HTTP calls).
    pub async fn sync_official_bulk_pricing_if_missing(
        &self,
        request: BulkPricingSyncRequest,
        document_scoped_empty: bool,
        cancel: &dyn CancellationCheck,
    ) -> Result<BulkPricingSyncResult, ApplicationError> {
        let regions = sync_plan::normalize_regions(&request.regions);
        if document_scoped_empty {
            return Ok(sync_plan::unchanged_sync_summary(
                self.load_verified_bulk_snapshot().as_ref(),
                regions,
            ));
        }
        let Some(snapshot) = self.load_verified_bulk_snapshot() else {
            return self.sync_official_bulk_pricing(request, cancel).await;
        };
        let fresh = sync_plan::is_snapshot_fresh(
            &snapshot.publication_date,
            self.clock.now_unix_secs(),
            OFFLINE_PRICE_TTL_DAYS,
        );
        if !fresh || request.services.is_empty() {
            return self.sync_official_bulk_pricing(request, cancel).await;
        }
        match sync_plan::missing_bulk_rates(&snapshot, &regions, &request.services) {
            None => Ok(sync_plan::unchanged_sync_summary(Some(&snapshot), regions)),
            Some((missing_regions, missing_services)) => {
                self.sync_official_bulk_pricing(
                    BulkPricingSyncRequest {
                        regions: missing_regions,
                        services: missing_services,
                        base_url_override: request.base_url_override,
                    },
                    cancel,
                )
                .await
            }
        }
    }

    /// Returns public pricing catalog metadata (SKU hints, regions, snapshot date/hash).
    pub fn pricing_catalog_metadata(&self) -> PricingCatalogMetadata {
        let snapshot = self.load_verified_bulk_snapshot();
        catalog_metadata(snapshot.as_ref())
    }

    pub async fn discover_cloud_preview(
        &self,
        target_req: &CloudDiscoveryTargetRequest,
        discovery_req: DiscoveryRequest,
        existing_doc: Option<&ArchitectureDocument>,
        document_id: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<DiscoveryPreview, ApplicationError> {
        self.discover_cloud_preview_with_options(
            target_req,
            discovery_req,
            crate::cloud_service::DiscoverPreviewOptions {
                existing_doc,
                merge_page_id: None,
                document_id,
                document_title: None,
            },
            cancel,
        )
        .await
    }

    pub async fn discover_cloud_preview_with_options(
        &self,
        target_req: &CloudDiscoveryTargetRequest,
        discovery_req: DiscoveryRequest,
        opts: crate::cloud_service::DiscoverPreviewOptions<'_>,
        cancel: &dyn CancellationCheck,
    ) -> Result<DiscoveryPreview, ApplicationError> {
        let adapter = self
            .cloud_discovery_factory
            .build_discovery(target_req)
            .map_err(ApplicationError::Port)?;
        let snap = self.catalog.snapshot();
        CloudDiscoveryService::new(&snap)
            .discover_preview_with_options(adapter.as_ref(), discovery_req, opts, cancel)
            .await
    }

    pub async fn probe_ministack_endpoint(
        &self,
        raw_endpoint: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<p2a_ports::MinistackHealthReport, ApplicationError> {
        let endpoint = self.validate_loopback_http_endpoint(raw_endpoint)?;
        self.cloud_discovery_factory
            .probe_ministack_endpoint(&endpoint, cancel)
            .await
            .map_err(ApplicationError::Port)
    }

    pub fn estimate_offline_with_options(
        &self,
        doc: &ArchitectureDocument,
        options: &PricingEstimateOptions,
    ) -> Result<PricingReport, ApplicationError> {
        match self.load_verified_bulk_snapshot() {
            Some(snapshot) => crate::pricing_service::estimate_offline_for_page_with_snapshot(
                doc,
                options,
                Some(&snapshot),
            ),
            None => self.pricing.estimate_offline_with_options(doc, options),
        }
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
        self.estimate_online_cost_with_profile(doc, options, None, cancel)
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
