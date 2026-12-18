//! Pure hexagonal ports and boundary contracts for `prompt2aws`.
//!
//! Architectural invariants (AGENTS.md §3, §4, §16.0, `ADR-023`):
//! - Zero runtime/OS/network dependencies (`tokio`, `reqwest`, `rusqlite`, `aws-sdk-*`
//!   are strictly forbidden here) so `p2a-ports` remains a pure Hexagonal core crate.
//! - Small, single-purpose ISP port traits (`AiProviderPort`, `AiProviderProbePort`,
//!   `AiProviderFactoryPort`, `EndpointUrlValidatorPort`, `ModelProfileRepository`,
//!   `SessionByokStore`, `CatalogCacheReader`, `CatalogRemoteSyncer`, `IconAssetResolverPort`,
//!   `CloudDiscoveryPort`, `CloudDiscoveryFactoryPort`, `SecretReader`, `SecretWriter`,
//!   `SecretStore`, `PolicyPort`, `ApprovalTokenVerifierPort`, persistence repositories,
//!   and `IacCliValidatorPort`).
//! - Pure cancellation abstraction (`CancellationCheck`) independent of any async runtime.

pub mod ai;
pub mod ai_registry;
pub mod cancellation;
pub mod catalog;
pub mod clock;
pub mod cloud;
pub mod error;
pub mod iac;
pub mod model_profile;
pub mod network;
pub mod persistence;
pub mod persistence_iac;
pub mod persistence_runs;
pub mod persistence_workspace;
pub mod policy;
pub mod pricing;
pub mod secret;

pub use ai::{
    AiCompletionRequest, AiCompletionResponse, AiDeltaSink, AiExecutionHooks, AiImageAttachment,
    AiProbeRequest, AiProbeResponse, AiProviderBuildRequest, AiProviderCapabilities,
    AiProviderFactoryPort, AiProviderPort, AiProviderProbePort, AiRetryAttemptEvent,
    AiRetryObserver, BoxFuture, EndpointUrlValidatorPort, ReasoningEffort, TokenUsage,
    AI_PROVIDER_OPTION_AWS_REGION, ALLOWED_IMAGE_MIME_TYPES, MAX_IMAGE_BASE64_BYTES,
};
pub use ai_registry::{
    builtin_ai_provider_secret_key, find_builtin_ai_provider, is_supported_builtin_model_protocol,
    AiProviderMetadata, AiProviderStaticCapabilities, BUILTIN_AI_PROVIDERS,
};
pub use cancellation::{AtomicCancelFlag, CancellationCheck, NeverCancelled};
pub use catalog::{
    CatalogArchiveSyncPort, CatalogCacheReader, CatalogRemoteSyncer, CatalogSyncResult,
    IconAssetResolverPort,
};
pub use clock::{ClockPort, FixedClock};
pub use cloud::{
    is_valid_aws_profile_name, CloudDiscoveryFactoryPort, CloudDiscoveryPort,
    CloudDiscoveryTargetInfo, CloudDiscoveryTargetRequest, CloudGovernanceFactoryPort,
    CloudGovernancePort, CloudLogsPort, CloudResourceKind, CloudTargetKind, DiscoveredGraph,
    DiscoveredRelation, DiscoveredResource, DiscoveryRequest, LiveConfigComplianceItem,
    LiveGovernanceFinding, LiveGovernanceReport, LiveGovernanceScanRequest, LiveGovernanceSource,
    LiveGovernanceSourceReport, LiveGovernanceSourceStatus, LogEvent, LogQueryRequest,
    LogQueryResponse, WaImprovementItem, WaLensReviewSummary, WaWorkloadSummary,
    CLOUD_RESOURCE_KIND_ATTR, MAX_DISCOVERED_RESOURCES, MAX_LOG_BYTES, MAX_LOG_EVENTS,
};
pub use error::{port_error_codes, PortError, PortErrorCategory};
pub use iac::{
    IacCliValidationOutcome, IacCliValidationRequest, IacCliValidatorPort,
    DEFAULT_IAC_CLI_TIMEOUT_SECS, MAX_IAC_CLI_OUTPUT_BYTES,
};
pub use model_profile::{
    ModelProfileMetadataRecord, ModelProfileMetadataRepository, ModelProfileRepository,
    ModelStorageMode, SessionByokStore, SessionModelProfile,
};
pub use network::NetworkState;
pub use p2a_schema::ArchitectureDocument;
pub use persistence::{
    AuditEventRecord, AuditLogPort, ChatHistoryRepository, ChatMessageRecord,
    DocumentHistoryCursor, DocumentHistoryState, DocumentReadPort, DocumentSummary,
    DocumentVersionRecord, DocumentVersionSnapshot, DocumentVersionSummary, DocumentWritePort,
    DriftIntentRepository, DriftSyncIntentRecord, HistoryCursorPort, ProposalLifecyclePort,
    ProposalQueryFilter, ProposalQueryPort, ProposalRecord, ProposalSyncSummary,
    ProposalTerminalReceipt, RunCasSpec, RunStateCasUpdate, RuntimeRunRecord, RuntimeRunStore,
    RuntimeRunSyncSummary, VersionSnapshotPort, WorkspaceFileReadPort, WorkspaceIacFileEntry,
    WorkspaceIacReader, WorkspaceIacWriter, WorkspaceLeaseGuard, WorkspaceLeaseHandle,
    WorkspaceLeaseInfo, WorkspaceLeasePort, WorkspaceRuntimeDescriptor,
    WorkspaceRuntimeDescriptorPort, WorkspaceWaiverPort, WorkspaceWaiverRecord,
    WorkspaceWatermarkPort, DEFAULT_WORKSPACE_LEASE_TTL_SECS, MAX_IAC_DIR_DEPTH,
    MAX_IAC_FILE_BYTES, MAX_IAC_LIST_FILES, MAX_REDO_STACK,
};
pub use policy::{
    ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalToken, ApprovalTokenVerifierPort,
    PolicyPort, ProposalId, ProposedAction, VerifyApprovalTokenRequest, VerifyTokenBindingRequest,
};
pub use pricing::{
    BulkPricingSnapshotData, BulkPricingSyncRequest, BulkPricingSyncResult, BulkSkuRate,
    CloudPricingFactoryPort, CloudPricingPort, CloudPricingTargetRequest, PriceQuote,
    PriceQuoteRequest, PriceUnit, PricingBulkSyncPort, PricingQuoteCachePort,
};
pub use secret::{
    EntropySourcePort, SecretKey, SecretReader, SecretStore, SecretString, SecretWriter,
};
