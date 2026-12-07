//! Pure WASM 3-stage long-specification analyzer, decomposer, page synthesizer,
//! and requirements coverage auditor (`B7-0` & `B7-1`).

pub mod analyzer;
pub mod blueprint;
pub mod coverage;
pub mod decomposer;
pub mod phrase_matcher;
pub mod planner;

use p2a_validator::ArchitectureValidator;

use crate::error::AiError;
use crate::healer::{compute_effective_long_spec_budget, MonotonicBudgetTracker, MonotonicClock};
use crate::progress::{AiProgressEvent, AiProgressStage};
use crate::prompt::SYSTEM_PROMPT_VERSION;

pub use analyzer::{
    analyze_spec, validate_mode_admission, LongSpecMode, SpecAnalysis, SpecSection, SpecTier,
    LONG_HINT_LIMIT, LONG_MAX_CHARS, LONG_MAX_SECTIONS, LONG_SPEC_DEFAULT_OUTPUT_TOKENS,
    MAX_INPUT_BYTES, MAX_INPUT_CHARS, MAX_SECTIONS, MAX_SECTION_BYTES, STANDARD_HINT_LIMIT,
    STANDARD_MAX_CHARS, STANDARD_MAX_SECTIONS, ULTRA_LONG_HINT_LIMIT, ULTRA_LONG_MAX_HINT_LIMIT,
};
pub use blueprint::{
    parse_and_validate_blueprint, validate_and_normalize_blueprint, ArchitectureBlueprint,
    BlueprintSourceSection, CrossPageLink, LongSpecProvenance, PlannedPage, RequirementPriority,
    SpecRequirement, MAX_BLUEPRINT_PAGES, MAX_BLUEPRINT_REQUIREMENTS, MAX_CROSS_PAGE_LINKS,
    MAX_ESTIMATED_NODES_PER_PAGE, MAX_SHARED_BOUNDARY_REFS,
};
pub use coverage::{
    audit_requirements_coverage, CoverageItemStatus, LongSpecSynthesisRequest,
    LongSpecSynthesisResult, SpecCoverageItem, SpecCoverageReport, COVERAGE_POLICY_VERSION,
    DEFAULT_COVERAGE_THRESHOLD_PCT,
};
pub use decomposer::{
    build_blueprint_source_sections, build_single_page_fallback_blueprint,
    decompose_spec_to_blueprint, DecomposeInput,
};
pub use phrase_matcher::{
    extract_ngrams, fold_vietnamese_accents, match_bilingual_aws_services, normalize_for_matching,
    select_section_spread_hints, tokenize_unicode_words, CatalogMatchHit, SectionKeywordBucket,
};
pub use planner::{
    synthesize_blueprint_pages, synthesize_blueprint_pages_with_report, PlannerInput,
};

fn emit_stage(req: &LongSpecSynthesisRequest<'_>, stage: AiProgressStage, msg: impl Into<String>) {
    req.progress.on_progress(AiProgressEvent::new(
        req.request_id,
        req.provider.provider_id(),
        stage,
        1,
        1,
        msg,
    ));
}

/// Pure WASM 3-Stage Long-Spec Synthesis Pipeline (`AnalyzingSpec -> DecomposingBlueprint -> SynthesizingPage -> AuditingCoverage`).
pub async fn run_long_spec_synthesis(
    req: LongSpecSynthesisRequest<'_>,
) -> Result<LongSpecSynthesisResult, AiError> {
    if req.cancel.is_cancelled() {
        emit_stage(&req, AiProgressStage::Failed, "Operation cancelled");
        return Err(AiError::Cancelled);
    }
    emit_stage(
        &req,
        AiProgressStage::AnalyzingSpec,
        "Analyzing specification sections and admission limits...",
    );
    let analysis = analyze_spec(req.user_prompt)?;
    validate_mode_admission(&analysis, req.config.spec_mode)?;
    req.config
        .egress_policy
        .check_provider(req.provider, req.config.model.as_deref())?;

    let caps = req.provider.capabilities();
    let budget = compute_effective_long_spec_budget(
        analysis.tier,
        req.config.max_output_tokens,
        false,
        &caps,
        &req.config.egress_policy,
        &req.config.admission_policy,
        req.config.deadline_ms,
    );
    let clock = req
        .config
        .clock
        .clone()
        .unwrap_or_else(MonotonicClock::platform_start);
    let mut tracker = MonotonicBudgetTracker::new(budget);
    let (source_sections, section_manifest_digest) =
        build_blueprint_source_sections(req.user_prompt, &analysis);

    let (blueprint, used_fallback_single_page) = decompose_spec_to_blueprint(DecomposeInput {
        provider: req.provider,
        registry: req.registry,
        prompt: req.user_prompt,
        analysis: &analysis,
        source_sections: &source_sections,
        request_id: req.request_id,
        config: req.config,
        max_pages: req.max_pages,
        max_requirements: req.max_requirements,
        tracker: &mut tracker,
        clock: &clock,
        cancel: req.cancel,
        progress: req.progress,
    })
    .await?;

    let (document, warnings, norm_report) = synthesize_blueprint_pages_with_report(PlannerInput {
        provider: req.provider,
        registry: req.registry,
        document_id: req.document_id,
        document_title: req.document_title,
        prompt: req.user_prompt,
        analysis: &analysis,
        blueprint: &blueprint,
        config: req.config,
        tracker: &mut tracker,
        clock: &clock,
        cancel: req.cancel,
        progress: req.progress,
    })
    .await?;

    emit_stage(
        &req,
        AiProgressStage::Validating,
        format!("Validating synthesized {} page(s)...", document.pages.len()),
    );
    let validation =
        ArchitectureValidator::new(req.registry).validate(&document, req.config.validator_options);

    emit_stage(
        &req,
        AiProgressStage::AuditingCoverage,
        format!(
            "Auditing coverage across {} requirement(s)...",
            blueprint.requirements.len()
        ),
    );
    let coverage_report = audit_requirements_coverage(
        &blueprint,
        &document,
        &validation,
        req.registry,
        &analysis.source_sha256,
        req.coverage_threshold_pct,
    );
    emit_stage(
        &req,
        AiProgressStage::Ready,
        format!(
            "Multi-page preview ready ({} page(s), {:.1}% coverage).",
            document.pages.len(),
            coverage_report.coverage_pct
        ),
    );

    let cumulative_tokens = tracker.budget.cumulative_used_tokens;
    Ok(LongSpecSynthesisResult {
        document,
        validation,
        blueprint,
        provenance: LongSpecProvenance {
            source_digest: analysis.source_sha256,
            section_manifest_digest,
            prompt_contract_version: SYSTEM_PROMPT_VERSION.to_string(),
            budget: tracker.budget,
            catalog_content_hash: coverage_report.catalog_content_hash.clone(),
            ruleset_hash: coverage_report.ruleset_hash.clone(),
            used_fallback_single_page,
            cumulative_tokens,
        },
        coverage_report,
        normalization_report: Some(norm_report),
        warnings,
    })
}
