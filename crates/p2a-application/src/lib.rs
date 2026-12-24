//! Application layer: pure use cases, narrow domain facades, approval policy, and AI/export/drift orchestration.
//!
//! Zero OS, SQLite, Tokio, keyring, ZIP, or HTTP dependencies — interacts with infrastructure strictly through
//! `p2a-ports` traits (`AGENTS.md` §3-§4, `ADR-016`, `S2-2`, `S2-3`, `S2-4`, `S2-7`).

#![forbid(unsafe_code)]

pub mod ai_service;
pub mod app_services;
pub mod catalog_metadata;
pub mod catalog_service;
pub mod cloud_service;
pub mod error;
pub mod facades;
pub mod governance_service;
pub mod pricing_service;
pub mod render_export;
pub mod runtime_runs;
pub mod sample_templates;
pub mod workspace_policy;
pub mod workspace_service;

pub use ai_service::approval_tokens::{
    ApprovalTokenService, IssueActionTokenRequest, IssueForActionRequest,
};
pub use ai_service::model_profile::{
    byok_provider_secret_key, is_supported_model_protocol, wrap_profile_tuned_provider,
    ByokProviderReadiness, ByokProviderSources, ByokStatus, ModelProfileService, ProbeModelRequest,
    ProfileTunedAiProvider, ResolveAiProviderRequest, ResolvedAiProvider, SaveModelProfileRequest,
    MAX_MODEL_MAX_OUTPUT_TOKENS, MIN_MODEL_MAX_OUTPUT_TOKENS,
};
pub use ai_service::{
    build_autofix_proposal_preview, filter_build_chat_history, parse_explicit_build_intent,
    prepare_wire_patch_proposal, redact_chat_text, resolve_build_intent, summarize_prompt_for_chat,
    AiArchitectureService, AiProposalPreview, AskArchitectureRequest, AskArchitectureResponse,
    BoundedChatSummary, BuildIntentResolution, ChatHistoryTurn, CommitProposalRequest,
    CommitProposalResult, DistillSpecRequest, DistillSpecResponse, EnhanceIacRequest,
    EnhanceIacResponse, GenerateTopologyRequest, PatchTopologyRequest,
    PrepareWirePatchProposalRequest, ProposalAuditEvent, ProposalProvenance,
    ResolveBuildIntentRequest, ResolvedBuildIntent, WirePatchProposalOutcome,
    ENHANCE_DEFAULT_MAX_OUTPUT_TOKENS, LONG_SPEC_PREVIEW_RUN_KIND, MAX_ASK_CONTEXT_BYTES,
    MAX_ASK_PROMPT_BYTES, MAX_BOUNDED_CHAT_EXCERPT_BYTES,
};
pub use app_services::{
    AppServicePortOverrides, AppServicePorts, AppServices, AuthDeleteOutcome, NewChatTurn,
    PureAppServices,
};
pub use catalog_metadata::{BuiltinContainerMeta, CatalogMetadataResponse};
pub use catalog_service::{
    CatalogAdminService, CatalogIconAssetProvider, CatalogService, CatalogSummaryInfo,
    CatalogSyncSummary, MetadataOnlyIconResolver, ValidationService,
};
pub use cloud_service::ministack_sandbox_service::{
    deploy_diagram_to_ministack, execute_ministack_console, normalize_ministack_target,
    plan_ministack_resources, simulate_hybrid_with_ministack, teardown_diagram_from_ministack,
    HybridSimulationOutcome, HybridSimulationRequest, MiniStackDeployReport, MiniStackPlanReport,
    DEFAULT_MINISTACK_ENDPOINT, DEFAULT_MINISTACK_REGION,
};
pub use cloud_service::{
    map_discovered_graph_to_document, merge_discovered_into_existing, CloudDiscoveryService,
    CommitDiscoveryRequest, DiscoveryMergeSummary, DiscoveryPreview, DiscoveryProvenance,
};
pub use error::ApplicationError;
pub use facades::{
    AiArchitectFacade, AiArchitectPort, ApplyTopologyPatchWithApprovalRequest, AuthModelFacade,
    AuthModelPort, CloudPricingFacade, CloudPricingPort, CommitApprovedProposalInput,
    DeletePageWithApprovalRequest, DocumentCommandPort, DocumentCommands, DocumentQueries,
    DocumentQueryPort, DriftPreviewDiagramOutcome, GovernanceDriftFacade, GovernanceDriftPort,
    HistoryCursorStateView, PageChangePreviewOutcome, PageChangePreviewRequest, PageCommandPort,
    PageCommands, PagePreviewAction, ProposalWorkflowFacade, ProposalWorkflowPort,
    RenderExportFacade, RenderExportPort, RestoreVersionWithApprovalRequest,
    RestoreVersionWithV6CasInput, SaveDocumentWithApprovalRequest, VersionHistoryFacade,
    VersionHistoryPort, WorkspacePolicyFacade, WorkspacePolicyPort,
};
pub use governance_service::governance_report::GovernanceReportService;
pub use governance_service::waivers::{
    extract_policy_default_waivers_file, extract_policy_default_waivers_file_with_catalog,
    parse_trusted_waivers_str, select_waivers_for_document, validate_and_redact_waivers,
    ConfiguredWaiverCreateRequest, CreateWaiverRequest, RemoveWaiverRequest, UpdateWaiverRequest,
    WaiverEvaluationOutcome, WaiverMutationOutcome, WaiverService, WorkspaceWaiverSnapshot,
    DEFAULT_WAIVERS_REL_PATH, MAX_WAIVERS_COUNT, MAX_WAIVERS_FILE_BYTES, WAIVERS_SCHEMA_VERSION,
};
pub use governance_service::{
    parse_guardrail_policy, reconcile_review, ArchitectureGovernanceService,
    ArchitectureReviewBundle, CompareDiagramDiscoveredRequest, CompareDiagramIacRequest,
    FindingAutoFixPreview, FindingAutoFixRequest, LiveGovernanceMatchConfidence,
    LiveGovernanceNodeMatch, LiveGovernanceReviewBundle, PatchGuardrailPreview,
    PreviewPatchGuardrailsRequest, ReviewDocumentRequest, SourceComparisonBundle,
};
pub use p2a_ai::{
    AiProgressSink, ArchitectureBlueprint, DistillMode, HygieneChange, HygieneDiagnostic,
    HygieneRule, LongSpecMode, LongSpecProvenance, NoopProgressSink, NormalizationReport,
    SpecCoverageReport,
};
pub use p2a_drift::{ArchitectureSourceKind, SourceOfTruthPolicy};
pub use p2a_export::{
    DrawioImportOptions, ExportOutput, IconAssetProvider, ImportOutput, MermaidImportOptions,
    NoIconAssets, WarningSeverity,
};
pub use p2a_iac::{HclValidationReport, IacImportPreview, TerraformBundle};
pub use p2a_simulation::SimulationConfig;
pub use p2a_validator::ValidatorOptions;
pub use p2a_well_architected::{render_review_markdown, AutoFixPlan, PolicyWaiver};
pub use pricing_service::spec_generator::{
    generate_offline_architecture_spec, GenerateSpecRequest, GeneratedArchitectureSpec,
};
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
pub use render_export::iac_service::{
    IacEmitOverrides, IacImportPreviewBundle, IacService, IacTargetFormat,
    SandboxHclValidationResult, MAX_IAC_PREVIEW_BYTES,
};
pub use render_export::simulation_service::{
    build_simulation_config, parse_simulation_routing_mode, SimulationConfigInput,
    SimulationOutcome, SimulationProvenance, SimulationService,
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
pub use runtime_runs::drift_sync::{
    CloudDriftCompareRequest, DriftCompareDirectionalRequest, DriftComparePathOutcome,
    DriftComparePathRequest, DriftCoordinatorConfig, DriftRecoveryItem, DriftRecoveryOutcome,
    DriftSyncApplyOutcome, DriftSyncApplyRequest, DriftSyncCoordinator, DriftSyncDirection,
    WebDriftCompareOutcome, WebDriftCompareRequest, DRIFT_SYNC_PROPOSAL_RUN_KIND,
};
pub use runtime_runs::{
    CommitHumanApprovedProposalRequest, CreateDeleteRequestProposal, CreateRestoreRequestProposal,
    CreateSignedDiagramToIacProposalRequest, CreateTypedMcpProposalRequest,
    DecideMcpProposalRequest, DecideProposalCasRequest, DeleteImpactPreviewInfo,
    DriftSyncPreviewInfo, McpProposalAppliedOutcome, McpProposalCommittedOutcome,
    McpProposalDecision, McpProposalDecisionOutcome, McpProposalInboxItem,
    McpProposalPreviewBundle, ProposalDecisionService, ProposalDispatchService,
    ProposalInspectionSummary, ProposalPreviewService, ProposalServiceConfig, ProposalSubtype,
    RecordReviewRunRequest, RestoreSnapshotPreviewInfo, RuntimeRunRecordService,
    ALL_PROPOSAL_KINDS, MCP_DELETE_REQUEST_RUN_KIND, MCP_PROPOSAL_RUN_KIND,
    MCP_RESTORE_REQUEST_RUN_KIND,
};
pub use workspace_policy::audit_trail::{
    sanitize_audit_value, AuditSequenceCounter, AuditTrailService,
};
pub use workspace_policy::policy::DefaultApprovalPolicy;
pub use workspace_policy::release_update::{ReleaseUpdateService, RELEASE_UPDATE_LEASE_OWNER};
pub use workspace_policy::runtime_descriptor::{
    canonical_loopback_base_url, compute_workspace_id_hash, is_strict_loopback_host,
    percent_encode_rfc3986, LoopbackRuntimeDescriptor, RuntimeHandoffService, WebHandoffTarget,
    MAX_RUNTIME_DESCRIPTOR_BYTES, RUNTIME_DESCRIPTOR_LIVENESS_STATUS, RUNTIME_DESCRIPTOR_REL_PATH,
    RUNTIME_DESCRIPTOR_SCHEMA_VERSION,
};
pub use workspace_policy::workspace_watch::{
    WorkspaceChangeWatchService, WorkspaceWatchPollOutcome, WorkspaceWatchPollState,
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
    list_sample_template_catalog, replace_document_proposal_id, AddElementRequest,
    AddElementResult, AddElementType, AiLongSpecRunConfig, AiLongSpecRunCoordinator,
    ApplyLayoutCommandResult, ApplyTopologyCommandRequest, ApplyTopologyCommandResult,
    AutoLayoutRequest, AutoLayoutResult, CanvasEditService, CommitApprovedProposalRequest,
    CreateFromSampleRequest, DeleteDocumentApprovalChallenge, DeleteDocumentApprovedRequest,
    DeleteDocumentWithReceiptRequest, DeletePageRequest, DestructiveDiffSummary,
    DocumentImportService, DocumentLifecycleService, DuplicateElementsRequest,
    DuplicateElementsResult, DuplicatePinRect, DuplicateSnapshotPayload, DuplicatedElementRef,
    DuplicatedElementType, ImportOrReplaceDocumentRequest, ImportYamlOrJsonOutcome,
    ImportYamlOrJsonRequest, MoveNodeParentRequest, MoveNodeParentResult, PageMutationResult,
    PageService, PageVersionDiff, PreviewReplaceDocumentRequest, ProposalBaseDocService,
    ProposalCommitService, QuickConnectFrom, ReplaceDocumentPreview,
    RequestDeleteDocumentApprovalRequest, RestoreVersionRequest, RestoreVersionResult,
    RestoreVersionV6CasRequest, SampleDocumentOutcome, SampleDocumentService, SampleIconSummary,
    SampleTemplateCatalogEntry, SampleTemplateSpec, SaveDocumentRequest, UndoRedoResult,
    UndoRedoService, VersionDiffBundle, VersionDiffSummary, VersionHistoryService,
};
