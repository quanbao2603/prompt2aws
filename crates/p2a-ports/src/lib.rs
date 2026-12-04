//! Pure hexagonal ports and boundary contracts for `prompt2aws`.
//!
//! Architectural invariants (AGENTS.md §3, §4, §16.0):
//! - Zero runtime/OS/network dependencies (`tokio`, `reqwest`, `rusqlite`, `aws-sdk-*`
//!   are strictly forbidden here) so `p2a-ports` compiles cleanly to `wasm32-unknown-unknown`.
//! - Small, single-purpose port traits: `AiProviderPort`, `SecretStore`, `PolicyPort`
//!   (and persistence / cloud ports added in later phases).
//! - Pure cancellation abstraction (`CancellationCheck`) independent of any async runtime.

pub mod ai;
pub mod cancellation;
pub mod cloud;
pub mod error;
pub mod iac;
pub mod network;
pub mod persistence;
pub mod policy;
pub mod secret;

pub use ai::{
    AiCompletionRequest, AiCompletionResponse, AiImageAttachment, AiProviderCapabilities,
    AiProviderPort, BoxFuture, TokenUsage, ALLOWED_IMAGE_MIME_TYPES, MAX_IMAGE_BASE64_BYTES,
};
pub use cancellation::{AtomicCancelFlag, CancellationCheck, NeverCancelled};
pub use cloud::{
    CloudDiscoveryPort, CloudLogsPort, CloudPricingPort, CloudTargetKind, DiscoveredGraph,
    DiscoveredRelation, DiscoveredResource, DiscoveryRequest, LogEvent, LogQueryRequest,
    LogQueryResponse, PriceQuote, PriceQuoteRequest, MAX_DISCOVERED_RESOURCES, MAX_LOG_BYTES,
    MAX_LOG_EVENTS,
};
pub use error::{port_error_codes, PortError, PortErrorCategory};
pub use iac::{
    IacCliValidationOutcome, IacCliValidationRequest, IacCliValidatorPort,
    DEFAULT_IAC_CLI_TIMEOUT_SECS, MAX_IAC_CLI_OUTPUT_BYTES,
};
pub use network::NetworkState;
pub use persistence::{
    AuditEventRecord, AuditLogPort, DocumentRepository, DocumentSummary, DocumentVersionSnapshot,
    DocumentVersionSummary, RuntimeRunRecord, RuntimeRunRepository, VersionRepository,
};
pub use policy::{
    ApprovalActor, ApprovalDecision, ApprovalRequest, ApprovalToken, AuditCategory,
    DefaultApprovalPolicy, PolicyPort, ProposalId, ProposedAction,
};
pub use secret::{SecretKey, SecretStore, SecretString};
