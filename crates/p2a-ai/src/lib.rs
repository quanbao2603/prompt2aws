//! Pure AI semantic engine for `prompt2aws` (`p2a-ai`).
//!
//! Architectural invariants (`AGENTS.md` §4 & §7):
//! - Zero HTTP client, async runtime (`tokio`), filesystem, or OS dependencies (pure core).
//! - AI is a semantic assistant, never an authority: every provider output MUST pass
//!   `p2a_schema::parse_ai_wire_response` (rejecting coordinates/waypoints/XML) and
//!   `p2a_validator::ArchitectureValidator` before preview.
//! - Self-healing is strictly bounded (`1..=5`, default `3`) and never auto-commits.

#[cfg(feature = "benchmark")]
pub mod benchmark;
pub mod budget;
pub mod context;
pub mod diff;
pub mod error;
pub mod healer;
pub mod long_spec;
pub mod parser;
pub mod progress;
pub mod prompt;
pub mod spec;

#[cfg(feature = "benchmark")]
pub use benchmark::{
    aggregate_suite_report, render_markdown_report, BenchmarkTier, ExpectedContainer, ExpectedEdge,
    ExpectedNode, PrecisionRecallF1, VisionBenchmarkCase, VisionBenchmarkCaseInput,
    VisionBenchmarkCaseRun, VisionBenchmarkManifest, VisionBenchmarkManifestEntry,
    VisionBenchmarkReport, VisionBenchmarkScorer, VisionBenchmarkSuiteReport,
    VisionBenchmarkTierSummary, VisionGroundTruth,
};
pub use context::{
    select_catalog_hints, select_catalog_hints_for_request, DEFAULT_MAX_CATALOG_HINTS,
};
pub use diff::{summarize_topology_patch, TopologyDiffSummary};
pub use error::{ai_error_codes, AiError};
pub use healer::{
    canonicalize_patch_catalog_refs, compute_effective_long_spec_budget,
    extract_source_boundary_evidence, find_disconnected_component_groups,
    find_isolated_vision_nodes, find_suspicious_aws_edge_anomalies, normalize_ai_topology_patch,
    run_semantic_healing_request, AiEgressPolicy, DisconnectedComponentGroup,
    EffectiveLongSpecBudget, HealRoundOutcome, HealRoundTrace, HygieneChange, HygieneContext,
    HygieneDiagnostic, HygieneError, HygieneMode, HygieneRule, LongSpecAdmissionPolicy,
    MonotonicBudgetTracker, NormalizationReport, SemanticHealConfig, SemanticHealOutcome,
    SemanticHealRequest, SemanticHealStatus, SourceBoundaryEvidence,
    AI_VISION_DISCONNECTED_GROUP_CODE, AI_VISION_EDGE_AUDIT_CODE, AI_VISION_EDGE_SANITY_CODE,
    AI_VISION_ISOLATED_NODE_CODE, HYGIENE_RULE_VERSION, MAX_ALLOWED_HEAL_ROUNDS,
    MAX_EDGE_LABEL_SCALARS,
};
pub use long_spec::{
    analyze_spec, audit_requirements_coverage, build_blueprint_source_sections,
    build_single_page_fallback_blueprint, extract_ngrams, fold_vietnamese_accents,
    match_bilingual_aws_services, normalize_for_matching, parse_and_validate_blueprint,
    run_long_spec_synthesis, select_section_spread_hints, tokenize_unicode_words,
    validate_and_normalize_blueprint, validate_mode_admission, ArchitectureBlueprint,
    BlueprintSourceSection, CoverageItemStatus, CrossPageLink, LongSpecMode, LongSpecProvenance,
    LongSpecSynthesisRequest, LongSpecSynthesisResult, PlannedPage, RequirementPriority,
    SpecAnalysis, SpecCoverageItem, SpecCoverageReport, SpecRequirement, SpecSection, SpecTier,
    COVERAGE_POLICY_VERSION, DEFAULT_COVERAGE_THRESHOLD_PCT, LONG_HINT_LIMIT,
    LONG_SPEC_DEFAULT_OUTPUT_TOKENS, MAX_BLUEPRINT_PAGES, MAX_BLUEPRINT_REQUIREMENTS,
    MAX_INPUT_BYTES, MAX_INPUT_CHARS, MAX_SECTIONS, MAX_SECTION_BYTES, STANDARD_HINT_LIMIT,
    ULTRA_LONG_HINT_LIMIT, ULTRA_LONG_MAX_HINT_LIMIT,
};
pub use parser::{
    extract_and_parse_wire_patch, inspect_wire_truncation, TruncatedResponseDiagnostic,
    MAX_AI_RESPONSE_BYTES,
};
pub use progress::{
    complete_structured_request, complete_structured_with_progress, AiProgressEvent,
    AiProgressSink, AiProgressStage, AiRetryProgress, CompleteStructuredRequest, FnProgressSink,
    NoopProgressSink, AI_PROGRESS_SCHEMA_VERSION,
};
pub use prompt::{
    build_completion_request, classify_build_intent, distill_spec_deterministic,
    distill_spec_with_progress, BuildIntentDecision, BuildIntentInput, DistillMode,
    DistillSpecInput, DistillSpecOutcome, DistillSpecResult, PromptBuildInput,
    BLUEPRINT_DECOMPOSITION_PROMPT, DISTILL_DEFAULT_MAX_OUTPUT_TOKENS, DISTILL_SPEC_SYSTEM_PROMPT,
    FEW_SHOT_GENERATE_MULTI_TIER_EXAMPLE, FEW_SHOT_TOPOLOGY_PATCH_EXAMPLE,
    FEW_SHOT_VISUAL_EDGE_AUDIT_EXAMPLE, LARGE_TOPOLOGY_NODE_THRESHOLD, MAX_DISTILL_BRIEF_BYTES,
    MAX_DISTILL_DETECTED_SERVICES, SCOPED_PAGE_SYNTHESIS_NOTE, SYSTEM_PROMPT_VERSION,
    TRUNCATION_RECOVERY_NOTE,
};
