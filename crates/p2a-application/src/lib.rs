//! Application use-case orchestration layer (`p2a-application`).
//!
//! Minimal Hexagonal seam introduced in Phase 2A (D5 / H3): orchestrates
//! `p2a-validator` followed by `p2a-layout` without any filesystem, HTTP, CLI,
//! or persistence dependencies. Pure Hexagonal core (zero OS, network, or runtime dependencies).

pub mod ai_service;
pub mod app_services;
mod app_services_proposals;
mod app_services_read;
pub mod catalog_metadata;
pub mod catalog_service;
pub mod cloud_service;
pub mod document_export;
pub mod drift_sync;
pub mod error;
pub mod governance_service;
pub mod iac_service;
mod model_profile_byok;
pub mod model_profile_service;
pub mod model_profile_types;
pub mod policy;
pub mod pricing_service;
pub mod render_export_service;
pub mod runtime_run_decisions;
pub mod runtime_run_kind_decisions;
pub mod runtime_run_mcp;
pub mod runtime_run_preview;
mod runtime_run_preview_kinds;
pub mod runtime_run_queries;
pub mod runtime_run_service;
pub mod runtime_run_types;
pub mod sample_service;
pub mod sample_templates;
pub mod simulation_service;
pub mod validation_service;
pub mod workspace_service;

pub use ai_service::{
    redact_chat_text, summarize_prompt_for_chat, AiArchitectureService, AiProposalPreview,
    AskArchitectureRequest, AskArchitectureResponse, BoundedChatSummary, ChatHistoryTurn,
    CommitProposalRequest, CommitProposalResult, DistillSpecRequest, DistillSpecResponse,
    GenerateTopologyRequest, PatchTopologyRequest, ProposalAuditEvent, ProposalProvenance,
    LONG_SPEC_PREVIEW_RUN_KIND, MAX_ASK_CONTEXT_BYTES, MAX_ASK_PROMPT_BYTES,
    MAX_BOUNDED_CHAT_EXCERPT_BYTES,
};
pub use app_services::{
    AppServicePortOverrides, AppServicePorts, AppServices, AuthDeleteOutcome, NewChatTurn,
    PureAppServices,
};
pub use catalog_service::{
    BuiltinContainerMeta, CatalogIconAssetProvider, CatalogMetadataResponse, CatalogService,
    CatalogSyncSummary, MetadataOnlyIconResolver,
};
pub use cloud_service::{
    map_discovered_graph_to_document, merge_discovered_into_existing, CloudDiscoveryService,
    DiscoveryMergeSummary, DiscoveryPreview, DiscoveryProvenance,
};
pub use drift_sync::{
    DriftCompareDirectionalRequest, DriftComparePathOutcome, DriftComparePathRequest,
    DriftRecoveryItem, DriftRecoveryOutcome, DriftSyncApplyOutcome, DriftSyncApplyRequest,
    DriftSyncDirection, DRIFT_SYNC_PROPOSAL_RUN_KIND,
};
pub use error::ApplicationError;
pub use governance_service::{
    parse_guardrail_policy, ArchitectureGovernanceService, ArchitectureReviewBundle,
    FindingAutoFixPreview, IacImportPreviewBundle, PatchGuardrailPreview, SourceComparisonBundle,
    MAX_IAC_PREVIEW_BYTES,
};
pub use iac_service::{IacService, IacTargetFormat, SandboxHclValidationResult};
pub use model_profile_service::{
    byok_provider_secret_key, is_supported_model_protocol, ByokProviderReadiness,
    ByokProviderSources, ByokStatus, ModelProfileService, ProbeModelRequest,
    ResolveAiProviderRequest, ResolvedAiProvider, SaveModelProfileRequest,
    MAX_MODEL_MAX_OUTPUT_TOKENS, MIN_MODEL_MAX_OUTPUT_TOKENS,
};
pub use p2a_ai::{
    AiProgressSink, ArchitectureBlueprint, DistillMode, HygieneChange, HygieneDiagnostic,
    HygieneRule, LongSpecMode, LongSpecProvenance, NoopProgressSink, NormalizationReport,
    SpecCoverageReport,
};
pub use p2a_export::{
    DrawioImportOptions, ExportOutput, IconAssetProvider, ImportOutput, NoIconAssets,
};
pub use p2a_well_architected::AutoFixPlan;
pub use policy::DefaultApprovalPolicy;
pub use pricing_service::{
    compare_pricing_reports, compute_cost_delta, compute_cost_delta_with_options,
    estimate_architecture_cost_offline, estimate_offline_for_page, estimate_online_cost,
    estimate_online_cost_with_options, CostDeltaReport, NodeCostLine, OnlinePricingOutcome,
    PricingDiscrepancy, PricingEstimateOptions, PricingReport, PricingService,
    PricingWhatIfNodeOverride, OFFLINE_PRICE_SNAPSHOT_DATE, OFFLINE_PRICE_TTL_DAYS,
    PRICING_ENGINE_VERSION,
};
pub use render_export_service::{
    CanonicalExportFormat, DocumentExportRequest, DocumentExportResult, ExportArchitectureRequest,
    ExportArchitectureResult, ExportArchitectureService, ExportFormat, ImportArchitectureResult,
    ImportArchitectureService, LayoutService, RenderArchitectureRequest, RenderArchitectureResult,
};
pub use runtime_run_service::{
    CommitHumanApprovedProposalRequest, CreateDeleteRequestProposal, CreateRestoreRequestProposal,
    CreateTypedMcpProposalRequest, DecideMcpProposalRequest, DecideProposalCasRequest,
    DeleteImpactPreviewInfo, DriftSyncPreviewInfo, McpProposalAppliedOutcome,
    McpProposalCommittedOutcome, McpProposalDecision, McpProposalDecisionOutcome,
    McpProposalInboxItem, McpProposalPreviewBundle, ProposalInspectionSummary, ProposalSubtype,
    RestoreSnapshotPreviewInfo, RuntimeRunService, ALL_PROPOSAL_KINDS, MCP_DELETE_REQUEST_RUN_KIND,
    MCP_PROPOSAL_RUN_KIND, MCP_RESTORE_REQUEST_RUN_KIND,
};
pub use sample_service::{
    CreateFromSampleRequest, ImportYamlOrJsonOutcome, ImportYamlOrJsonRequest,
    SampleDocumentOutcome, SampleDocumentService, SampleTemplateSpec,
};
pub use simulation_service::{SimulationOutcome, SimulationProvenance, SimulationService};
pub use validation_service::ValidationService;
pub use workspace_service::{
    replace_document_proposal_id, AddElementRequest, AddElementResult, AddElementType,
    ApplyLayoutCommandResult, ApplyTopologyCommandResult, AutoLayoutRequest, AutoLayoutResult,
    DestructiveDiffSummary, DuplicateElementsRequest, DuplicateElementsResult, DuplicatePinRect,
    DuplicateSnapshotPayload, DuplicatedElementRef, DuplicatedElementType, MoveNodeParentRequest,
    MoveNodeParentResult, PageVersionDiff, QuickConnectFrom, ReplaceDocumentPreview,
    RestoreVersionResult, UndoRedoResult, VersionDiffBundle, VersionDiffSummary,
    WorkspaceDocumentService,
};
