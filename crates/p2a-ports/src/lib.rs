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

pub mod port_error_codes {
    pub const AUTH_FAILED: &str = "PORT_AUTH_FAILED";
    pub const RATE_LIMITED: &str = "PORT_RATE_LIMITED";
    pub const TIMEOUT: &str = "PORT_TIMEOUT";
    pub const CANCELLED: &str = "PORT_CANCELLED";
    pub const INVALID_RESPONSE: &str = "PORT_INVALID_RESPONSE";
    pub const NETWORK_ERROR: &str = "PORT_NETWORK_ERROR";
    pub const SIZE_LIMIT: &str = "PORT_SIZE_LIMIT";
    pub const POLICY_DENIED: &str = "PORT_POLICY_DENIED";
    pub const NOT_CONFIGURED: &str = "PORT_NOT_CONFIGURED";
    pub const MIGRATION_REQUIRED: &str = "PORT_MIGRATION_REQUIRED";
    pub const NOT_SUPPORTED: &str = "PORT_NOT_SUPPORTED";
    pub const CAPABILITY_DISABLED: &str = "PORT_CAPABILITY_DISABLED";
    pub const CONFLICT: &str = "PORT_CONFLICT";
    pub const LOCK_BUSY: &str = "PORT_LOCK_BUSY";
    pub const NOT_FOUND: &str = "PORT_NOT_FOUND";
    pub const INVALID_INPUT: &str = "PORT_INVALID_INPUT";
    pub const CSPRNG_UNAVAILABLE: &str = "PORT_CSPRNG_UNAVAILABLE";
    pub const INTERNAL: &str = "PORT_INTERNAL";
}

pub mod ai;
pub mod ai_registry;
pub mod cloud;
pub mod cloud_governance;
pub mod cloud_sso;
pub mod error;
pub mod ministack_sandbox;
pub mod model_profile;
pub mod persistence;
pub mod persistence_runs;
pub mod pricing;
pub mod release_update;
pub mod runtime_workspace;
pub mod security;

pub use cloud_governance as cloud_logs;
pub use runtime_workspace as cancellation;
pub use runtime_workspace as catalog;
pub use runtime_workspace as clock;
pub use runtime_workspace as iac;
pub use runtime_workspace as network;
pub use runtime_workspace as persistence_workspace;
pub use security as policy;
pub use security as secret;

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
pub use cloud::{
    is_valid_aws_profile_name, CloudDiscoveryFactoryPort, CloudDiscoveryPort,
    CloudDiscoveryTargetInfo, CloudDiscoveryTargetRequest, CloudResourceKind, CloudTargetKind,
    DiscoveredGraph, DiscoveredRelation, DiscoveredResource, DiscoveryRequest,
    EphemeralAwsCredentials, MinistackHealthReport, CLOUD_RESOURCE_KIND_ATTR,
    MAX_DISCOVERED_RESOURCES,
};
pub use cloud_governance::{
    is_valid_live_governance_region, CloudGovernanceFactoryPort, CloudGovernancePort,
    CloudLogsPort, LiveConfigComplianceItem, LiveGovernanceFinding, LiveGovernanceReport,
    LiveGovernanceScanRequest, LiveGovernanceSource, LiveGovernanceSourceReport,
    LiveGovernanceSourceStatus, LogEvent, LogQueryRequest, LogQueryResponse, WaImprovementItem,
    WaLensReviewSummary, WaWorkloadSummary, MAX_LOG_BYTES, MAX_LOG_EVENTS,
};
pub use cloud_sso::{
    mask_access_key_id, validate_aws_account_id, validate_aws_region_slug,
    validate_aws_sso_start_url, AwsSsoAccount, AwsSsoAuthPort, AwsSsoCredentialsGrant,
    AwsSsoDeviceAuth, AwsSsoPollOutcome, AwsSsoRole, AwsSsoStartRequest,
};
pub use error::{PortError, PortErrorCategory};
pub use ministack_sandbox::{
    MiniStackSandboxPort, SandboxConsoleRequest, SandboxConsoleResponse, SandboxDeployRequest,
    SandboxDeployStatus, SandboxProbeOutcome, SandboxResourceOutcome, SandboxResourceSpec,
    SandboxServiceKind,
};
pub use model_profile::{
    is_valid_model_profile_id, ModelProfileMetadataRecord, ModelProfileMetadataRepository,
    ModelProfileRepository, ModelStorageMode, SessionByokStore, SessionModelProfile,
};
pub use p2a_schema::ArchitectureDocument;
pub use persistence::{
    AuditLogPort, ChatHistoryRepository, ChatMessageRecord, DocumentHistoryCursor,
    DocumentHistoryState, DocumentReadPort, DocumentSummary, DocumentVersionRecord,
    DocumentVersionSnapshot, DocumentVersionSummary, DocumentWritePort, DriftIntentRepository,
    DriftSyncIntentRecord, HistoryCursorPort, ProposalLifecyclePort, ProposalQueryFilter,
    ProposalQueryPort, ProposalRecord, ProposalSyncSummary, ProposalTerminalReceipt, RunCasSpec,
    RunStateCasUpdate, RuntimeRunRecord, RuntimeRunStore, RuntimeRunSyncSummary,
    VersionSnapshotPort, WorkspaceFileReadPort, WorkspaceIacFileEntry, WorkspaceIacReader,
    WorkspaceIacWriter, WorkspaceLeaseGuard, WorkspaceLeaseHandle, WorkspaceLeaseInfo,
    WorkspaceLeasePort, WorkspaceRuntimeDescriptor, WorkspaceRuntimeDescriptorPort,
    WorkspaceWaiverPort, WorkspaceWaiverRecord, WorkspaceWatermarkPort,
    DEFAULT_WORKSPACE_LEASE_TTL_SECS, MAX_IAC_DIR_DEPTH, MAX_IAC_FILE_BYTES, MAX_IAC_LIST_FILES,
    MAX_REDO_STACK,
};
pub use pricing::{
    BulkPricingSnapshotData, BulkPricingSyncRequest, BulkPricingSyncResult, BulkSkuRate,
    CloudPricingFactoryPort, CloudPricingPort, CloudPricingTargetRequest, PriceQuote,
    PriceQuoteRequest, PriceUnit, PricingBulkSyncPort, PricingQuoteCachePort,
};
pub use release_update::{
    ReleaseApplyRequest, ReleaseApplyResult, ReleaseCheckRequest, ReleaseCheckResult,
    ReleaseRollbackResult, ReleaseUpdatePort, OFFICIAL_RELEASE_REPO,
};
pub use runtime_workspace::NetworkState;
pub use runtime_workspace::{AtomicCancelFlag, CancellationCheck, NeverCancelled};
pub use runtime_workspace::{
    AuditEventRecord, IacCliValidationOutcome, IacCliValidationRequest, IacCliValidatorPort,
    DEFAULT_IAC_CLI_TIMEOUT_SECS, MAX_IAC_CLI_OUTPUT_BYTES,
};
pub use runtime_workspace::{
    CatalogArchiveSyncPort, CatalogCacheReader, CatalogRemoteSyncer, CatalogSyncResult,
    IconAssetResolverPort,
};
pub use runtime_workspace::{ClockPort, FixedClock};
pub use security::{
    ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalToken, ApprovalTokenVerifierPort,
    EntropySourcePort, PolicyPort, ProposalId, ProposedAction, SecretKey, SecretReader,
    SecretStore, SecretString, SecretWriter, VerifyApprovalTokenRequest, VerifyTokenBindingRequest,
};
