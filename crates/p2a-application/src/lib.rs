//! Application layer: pure use cases, narrow domain facades, approval policy, and AI/export/drift orchestration.
//!
//! Zero OS, SQLite, Tokio, keyring, ZIP, or HTTP dependencies — interacts with infrastructure strictly through
//! `p2a-ports` traits (`AGENTS.md` §3-§4, `ADR-016`, `S2-2`, `S2-3`, `S2-4`, `S2-7`).

#![forbid(unsafe_code)]

pub mod ai_service;
pub mod app_services;
pub mod approval_tokens;
pub mod audit_trail;
pub mod catalog_admin;
pub mod catalog_metadata;
pub mod catalog_service;
pub mod cloud_service;
pub mod document_import;
pub mod drift_sync;
pub mod error;
pub mod facades;
pub mod governance_report;
pub mod governance_service;
pub mod iac_service;
pub mod model_profile;
pub mod policy;
pub mod pricing_service;
pub mod render_export;
pub mod runtime_descriptor;
pub mod runtime_runs;
pub mod sample_service;
pub mod sample_templates;
pub mod simulation_service;
pub mod validation_service;
pub mod waivers;
pub mod workspace_policy;
pub mod workspace_service;
pub mod workspace_watch;

pub use ai_service::{
    build_autofix_proposal_preview, prepare_wire_patch_proposal, redact_chat_text,
    summarize_prompt_for_chat, AiArchitectureService, AiLongSpecRunConfig,
    AiLongSpecRunCoordinator, AiProposalPreview, AskArchitectureRequest, AskArchitectureResponse,
    BoundedChatSummary, ChatHistoryTurn, CommitProposalRequest, CommitProposalResult,
    DistillSpecRequest, DistillSpecResponse, GenerateTopologyRequest, PatchTopologyRequest,
    PrepareWirePatchProposalRequest, ProposalAuditEvent, ProposalProvenance,
    WirePatchProposalOutcome, LONG_SPEC_PREVIEW_RUN_KIND, MAX_ASK_CONTEXT_BYTES,
    MAX_ASK_PROMPT_BYTES, MAX_BOUNDED_CHAT_EXCERPT_BYTES,
};
pub use app_services::{
    AppServicePortOverrides, AppServicePorts, AppServices, AuthDeleteOutcome, NewChatTurn,
    PureAppServices,
};
pub use approval_tokens::{ApprovalTokenService, IssueActionTokenRequest, IssueForActionRequest};
pub use audit_trail::{sanitize_audit_value, AuditSequenceCounter, AuditTrailService};
pub use catalog_admin::CatalogAdminService;
pub use catalog_service::{
    BuiltinContainerMeta, CatalogIconAssetProvider, CatalogMetadataResponse, CatalogService,
    CatalogSummaryInfo, CatalogSyncSummary, MetadataOnlyIconResolver,
};
pub use cloud_service::{
    map_discovered_graph_to_document, merge_discovered_into_existing, CloudDiscoveryService,
    CommitDiscoveryRequest, DiscoveryMergeSummary, DiscoveryPreview, DiscoveryProvenance,
};
pub use document_import::{
    DocumentImportService, ImportYamlOrJsonOutcome, ImportYamlOrJsonRequest,
};
pub use drift_sync::{
    DriftCompareDirectionalRequest, DriftComparePathOutcome, DriftComparePathRequest,
    DriftCoordinatorConfig, DriftRecoveryItem, DriftRecoveryOutcome, DriftSyncApplyOutcome,
    DriftSyncApplyRequest, DriftSyncCoordinator, DriftSyncDirection, WebDriftCompareOutcome,
    WebDriftCompareRequest, DRIFT_SYNC_PROPOSAL_RUN_KIND,
};
pub use error::ApplicationError;
pub use facades::{
    AiArchitectFacade, AiArchitectPort, ApplyTopologyPatchWithApprovalRequest, AuthModelFacade,
    AuthModelPort, CloudPricingFacade, CloudPricingPort, CommitApprovedProposalInput,
    DeletePageWithApprovalRequest, DocumentCommandPort, DocumentCommands, DocumentQueries,
    DocumentQueryPort, GovernanceDriftFacade, GovernanceDriftPort, HistoryCursorStateView,
    PageChangePreviewOutcome, PageChangePreviewRequest, PageCommandPort, PageCommands,
    PagePreviewAction, ProposalWorkflowFacade, ProposalWorkflowPort, RenderExportFacade,
    RenderExportPort, RestoreVersionWithApprovalRequest, RestoreVersionWithV6CasInput,
    SaveDocumentWithApprovalRequest, VersionHistoryFacade, VersionHistoryPort,
    WorkspacePolicyFacade, WorkspacePolicyPort,
};
pub use governance_report::GovernanceReportService;
pub use governance_service::{
    parse_guardrail_policy, reconcile_review, ArchitectureGovernanceService,
    ArchitectureReviewBundle, CompareDiagramIacRequest, FindingAutoFixPreview,
    FindingAutoFixRequest, LiveGovernanceMatchConfidence, LiveGovernanceNodeMatch,
    LiveGovernanceReviewBundle, PatchGuardrailPreview, PreviewPatchGuardrailsRequest,
    ReviewDocumentRequest, SourceComparisonBundle,
};
pub use iac_service::{
    IacImportPreviewBundle, IacService, IacTargetFormat, SandboxHclValidationResult,
    MAX_IAC_PREVIEW_BYTES,
};
pub use model_profile::{
    byok_provider_secret_key, is_supported_model_protocol, wrap_profile_tuned_provider,
    ByokProviderReadiness, ByokProviderSources, ByokStatus, ModelProfileService, ProbeModelRequest,
    ProfileTunedAiProvider, ResolveAiProviderRequest, ResolvedAiProvider, SaveModelProfileRequest,
    MAX_MODEL_MAX_OUTPUT_TOKENS, MIN_MODEL_MAX_OUTPUT_TOKENS,
};
pub use p2a_ai::{
    AiProgressSink, ArchitectureBlueprint, DistillMode, HygieneChange, HygieneDiagnostic,
    HygieneRule, LongSpecMode, LongSpecProvenance, NoopProgressSink, NormalizationReport,
    SpecCoverageReport,
};
pub use p2a_drift::SourceOfTruthPolicy;
pub use p2a_export::{
    DrawioImportOptions, ExportOutput, IconAssetProvider, ImportOutput, NoIconAssets,
    WarningSeverity,
};
pub use p2a_iac::{HclValidationReport, IacImportPreview, TerraformBundle};
pub use p2a_simulation::SimulationConfig;
pub use p2a_validator::ValidatorOptions;
pub use p2a_well_architected::{render_review_markdown, AutoFixPlan, PolicyWaiver};
pub use policy::DefaultApprovalPolicy;
pub use pricing_service::{
    aws_service_codes_for_document, build_filter_hash, catalog_metadata,
    catalog_slug_to_aws_service_code, compare_pricing_reports, compute_cost_delta,
    compute_cost_delta_with_options, compute_estimate_coverage, estimate_architecture_cost_offline,
    estimate_offline_for_page, estimate_offline_for_page_with_snapshot, estimate_online_cost,
    estimate_online_cost_with_context, estimate_online_cost_with_options,
    evaluate_budget_against_pricing, evaluate_budget_estimate, BillingModel,
    BudgetEstimateEvaluation, BudgetEvaluationStatus, CostDeltaReport, EstimateCoverage,
    EstimateStatus, NodeCostLine, OnlinePricingOutcome, OnlineQuoteContext, PriceBasis,
    PricingCatalogMetadata, PricingDiscrepancy, PricingEstimateOptions, PricingReport,
    PricingService, PricingWhatIfNodeOverride, WorkloadPreset, OFFLINE_PRICE_SNAPSHOT_DATE,
    OFFLINE_PRICE_TTL_DAYS, PRICING_ENGINE_VERSION,
};
pub use render_export::{
    CanonicalExportFormat, DocumentExportRequest, DocumentExportResult, ExportArchitectureRequest,
    ExportArchitectureResult, ExportArchitectureService, ExportFormat, ExportOptionsParser,
    ImportArchitectureResult, ImportArchitectureService, LayoutService, LruLayoutCache,
    MultipageBundleExportService, MultipageBundleRequest, PngPreviewRequest, PngPreviewResult,
    PreparedBundleManifestPage, PreparedMultipageBundle, RenderArchitectureRequest,
    RenderArchitectureResult, DETERMINISTIC_ZIP_DOS_DATE_TIME, MAX_BUNDLE_PAGES,
    MAX_BUNDLE_PNG_PIXELS, MAX_BUNDLE_UNCOMPRESSED_BYTES,
};
pub use runtime_descriptor::{
    canonical_loopback_base_url, compute_workspace_id_hash, is_strict_loopback_host,
    percent_encode_rfc3986, LoopbackRuntimeDescriptor, RuntimeHandoffService, WebHandoffTarget,
    MAX_RUNTIME_DESCRIPTOR_BYTES, RUNTIME_DESCRIPTOR_LIVENESS_STATUS, RUNTIME_DESCRIPTOR_REL_PATH,
    RUNTIME_DESCRIPTOR_SCHEMA_VERSION,
};
pub use runtime_runs::{
    CommitHumanApprovedProposalRequest, CreateDeleteRequestProposal, CreateRestoreRequestProposal,
    CreateSignedDiagramToIacProposalRequest, CreateTypedMcpProposalRequest,
    DecideMcpProposalRequest, DecideProposalCasRequest, DeleteImpactPreviewInfo,
    DriftSyncPreviewInfo, McpProposalAppliedOutcome, McpProposalCommittedOutcome,
    McpProposalDecision, McpProposalDecisionOutcome, McpProposalInboxItem,
    McpProposalPreviewBundle, ProposalDecisionService, ProposalDispatchService,
    ProposalInspectionSummary, ProposalPreviewService, ProposalServiceConfig, ProposalSubtype,
    RestoreSnapshotPreviewInfo, RuntimeRunRecordService, ALL_PROPOSAL_KINDS,
    MCP_DELETE_REQUEST_RUN_KIND, MCP_PROPOSAL_RUN_KIND, MCP_RESTORE_REQUEST_RUN_KIND,
};
pub use sample_service::{
    CreateFromSampleRequest, SampleDocumentOutcome, SampleDocumentService, SampleTemplateSpec,
};
pub use simulation_service::{SimulationOutcome, SimulationProvenance, SimulationService};
pub use validation_service::ValidationService;
pub use waivers::{
    extract_policy_default_waivers_file, extract_policy_default_waivers_file_with_catalog,
    parse_trusted_waivers_str, select_waivers_for_document, validate_and_redact_waivers,
    ConfiguredWaiverCreateRequest, CreateWaiverRequest, RemoveWaiverRequest, UpdateWaiverRequest,
    WaiverEvaluationOutcome, WaiverMutationOutcome, WaiverService, WorkspaceWaiverSnapshot,
    DEFAULT_WAIVERS_REL_PATH, MAX_WAIVERS_COUNT, MAX_WAIVERS_FILE_BYTES, WAIVERS_SCHEMA_VERSION,
};
pub use workspace_policy::{
    build_policy_preset_spec, effective_monthly_budget_usd, enforce_governance_fail_on,
    export_path_matches_globs, intersect_mcp_policy_with_catalog, render_policy_preset_yaml,
    resolve_effective_monthly_budget_usd, validate_monthly_budget_usd, CliWorkspacePolicy,
    EffectiveMcpPolicy, GovernanceFailOn, GovernanceWorkspacePolicy, McpPolicyRequest,
    McpWorkspacePolicy, StickyPolicySnapshot, StickyPolicyStatus, ToolCapabilityDescriptor,
    ToolCatalogView, WorkspacePolicyPreset, WorkspacePolicyService, WorkspacePolicySpec,
    MAX_WORKSPACE_POLICY_BYTES, MONTHLY_BUDGET_ADVISORY_MODE, MONTHLY_BUDGET_ENFORCED,
    WORKSPACE_POLICY_REL_PATH, WORKSPACE_POLICY_SCHEMA_VERSION,
};
pub use workspace_service::{
    delete_document_fingerprint, delete_document_proposal_id, delete_page_proposal_id,
    replace_document_proposal_id, AddElementRequest, AddElementResult, AddElementType,
    ApplyLayoutCommandResult, ApplyTopologyCommandRequest, ApplyTopologyCommandResult,
    AutoLayoutRequest, AutoLayoutResult, CanvasEditService, CommitApprovedProposalRequest,
    DeleteDocumentApprovalChallenge, DeleteDocumentApprovedRequest,
    DeleteDocumentWithReceiptRequest, DeletePageRequest, DestructiveDiffSummary,
    DocumentLifecycleService, DuplicateElementsRequest, DuplicateElementsResult, DuplicatePinRect,
    DuplicateSnapshotPayload, DuplicatedElementRef, DuplicatedElementType,
    ImportOrReplaceDocumentRequest, MoveNodeParentRequest, MoveNodeParentResult,
    PageMutationResult, PageService, PageVersionDiff, PreviewReplaceDocumentRequest,
    ProposalBaseDocService, ProposalCommitService, QuickConnectFrom, ReplaceDocumentPreview,
    RequestDeleteDocumentApprovalRequest, RestoreVersionRequest, RestoreVersionResult,
    RestoreVersionV6CasRequest, SaveDocumentRequest, UndoRedoResult, UndoRedoService,
    VersionDiffBundle, VersionDiffSummary, VersionHistoryService,
};
pub use workspace_watch::{
    WorkspaceChangeWatchService, WorkspaceWatchPollOutcome, WorkspaceWatchPollState,
};
