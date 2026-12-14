//! Pure hexagonal ports and boundary contracts for `prompt2aws`.
//!
//! Architectural invariants (AGENTS.md §3, §4, §16.0):
//! - Zero runtime/OS/network dependencies (`tokio`, `reqwest`, `rusqlite`, `aws-sdk-*`
//!   are strictly forbidden here) so `p2a-ports` remains a pure Hexagonal core crate.
//! - Small, single-purpose ISP port traits (`AiProviderPort`, `AiProviderProbePort`,
//!   `AiProviderFactoryPort`, `ModelProfileStore`, `CatalogSyncPort`, `IconAssetResolverPort`,
//!   `CloudDiscoveryPort`, `CloudDiscoveryFactoryPort`, `SecretStore`, `PolicyPort`,
//!   `ApprovalTokenVerifierPort`, persistence repositories, and `IacCliValidatorPort`).
//! - Pure cancellation abstraction (`CancellationCheck`) independent of any async runtime.

pub mod ai;
pub mod cancellation;
pub mod catalog;
pub mod cloud;
pub mod error;
pub mod iac;
pub mod model_profile;
pub mod network;
pub mod persistence;
pub mod persistence_iac;
pub mod persistence_runs;
pub mod policy;
pub mod secret;

pub use ai::{
    AiCompletionRequest, AiCompletionResponse, AiDeltaSink, AiImageAttachment, AiProbeRequest,
    AiProbeResponse, AiProviderBuildRequest, AiProviderCapabilities, AiProviderFactoryPort,
    AiProviderPort, AiProviderProbePort, AiRetryAttemptEvent, AiRetryObserver, BoxFuture,
    ReasoningEffort, TokenUsage, ALLOWED_IMAGE_MIME_TYPES, MAX_IMAGE_BASE64_BYTES,
};
pub use cancellation::{AtomicCancelFlag, CancellationCheck, NeverCancelled};
pub use catalog::{CatalogSyncPort, CatalogSyncResult, IconAssetResolverPort};
pub use cloud::{
    CloudDiscoveryFactoryPort, CloudDiscoveryPort, CloudDiscoveryTargetInfo,
    CloudDiscoveryTargetRequest, CloudLogsPort, CloudPricingPort, CloudTargetKind, DiscoveredGraph,
    DiscoveredRelation, DiscoveredResource, DiscoveryRequest, LogEvent, LogQueryRequest,
    LogQueryResponse, PriceQuote, PriceQuoteRequest, MAX_DISCOVERED_RESOURCES, MAX_LOG_BYTES,
    MAX_LOG_EVENTS,
};
pub use error::{port_error_codes, PortError, PortErrorCategory};
pub use iac::{
    IacCliValidationOutcome, IacCliValidationRequest, IacCliValidatorPort,
    DEFAULT_IAC_CLI_TIMEOUT_SECS, MAX_IAC_CLI_OUTPUT_BYTES,
};
pub use model_profile::{
    ModelProfileMetadataRecord, ModelProfileMetadataRepository, ModelProfileStore,
    ModelStorageMode, SessionModelProfile,
};
pub use network::NetworkState;
pub use p2a_schema::ArchitectureDocument;
pub use persistence::{
    AuditEventRecord, AuditLogPort, ChatHistoryRepository, ChatMessageRecord,
    DocumentHistoryCursor, DocumentHistoryState, DocumentRepository, DocumentSummary,
    DocumentVersionRecord, DocumentVersionSnapshot, DocumentVersionSummary, DriftIntentRepository,
    DriftSyncIntentRecord, ProposalQueryFilter, ProposalRecord, ProposalSyncSummary,
    ProposalTerminalReceipt, RunCasSpec, RunStateCasUpdate, RuntimeRunRecord, RuntimeRunRepository,
    RuntimeRunSyncSummary, VersionRepository, WorkspaceIacFileEntry, WorkspaceIacFilePort,
    WorkspaceLeaseGuard, WorkspaceLeaseHandle, WorkspaceLeaseInfo, WorkspaceLeasePort,
    WorkspaceWatermarkPort, DEFAULT_WORKSPACE_LEASE_TTL_SECS, MAX_IAC_DIR_DEPTH,
    MAX_IAC_FILE_BYTES, MAX_IAC_LIST_FILES, MAX_REDO_STACK,
};
pub use policy::{
    ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalToken, ApprovalTokenVerifierPort,
    PolicyPort, ProposalId, ProposedAction,
};
pub use secret::{EntropySourcePort, SecretKey, SecretStore, SecretString};
