//! Bounded semantic self-healing loop orchestration (`AGENTS.md` §7.2 & §12).

use p2a_ports::{AiCompletionResponse, PortErrorCategory, TokenUsage};
use p2a_schema::{
    apply_topology_patch, ArchitectureDocument, PatchApplyOutcome, Severity, TopologyPatch,
    ValidationIssue, ValidationReport,
};
use p2a_security_core::Redactor;
use p2a_validator::ArchitectureValidator;

use crate::context::select_catalog_hints_for_request;
use crate::error::{ai_error_codes, AiError};
use crate::healer::catalog_canonicalize::canonicalize_patch_catalog_refs;
use crate::healer::vision_audit::{run_vision_audit_if_needed, VisionAuditResult};
use crate::healer::{
    compute_effective_long_spec_budget, usage_token_count, HealLoopState, HealRoundOutcome,
    HealRoundTrace, HealRunCtx, MonotonicBudgetTracker, MonotonicClock, Pass1Candidate,
    SemanticHealOutcome, SemanticHealRequest, SemanticHealStatus, MAX_ALLOWED_HEAL_ROUNDS,
};
use crate::long_spec::{analyze_spec, validate_mode_admission};
use crate::parser::extract_and_parse_wire_patch;
use crate::progress::{complete_structured_with_progress, AiProgressEvent, AiProgressStage};
use crate::prompt::{build_completion_request, PromptBuildInput};

const VISION_MIN_CATALOG_HINTS: usize = 96;
const AI_VISION_EMPTY_EXTRACTION_CODE: &str = "AI_VISION_EMPTY_EXTRACTION";

enum RoundOutcome {
    Done(Box<SemanticHealOutcome>),
    RetryNextRound,
}

/// Runs bounded semantic generation/patching using a cohesive [`SemanticHealRequest`].
/// NEVER commits or writes to disk.
pub async fn run_semantic_healing_request(
    req: SemanticHealRequest<'_>,
) -> Result<SemanticHealOutcome, AiError> {
    let (ctx, initial_budget) = prepare_run_context(req)?;
    let mut state = HealLoopState {
        feedback_errors: Vec::new(),
        traces: Vec::new(),
        last_validation: ValidationReport::default(),
        last_raw_redacted: None,
        last_model_id: ctx
            .config
            .model
            .clone()
            .unwrap_or_else(|| ctx.provider.capabilities().model_id),
        prompt_redactions: 0,
        cumulative_tokens: 0,
        budget_tracker: MonotonicBudgetTracker::new(initial_budget),
    };

    for round in 1..=ctx.config.max_heal_rounds {
        if let RoundOutcome::Done(outcome) = execute_round(&ctx, &mut state, round).await? {
            return Ok(*outcome);
        }
    }

    ctx.emit(
        AiProgressStage::Failed,
        ctx.config.max_heal_rounds,
        format!(
            "Validation still failing after {} round(s)",
            ctx.config.max_heal_rounds
        ),
    );
    Ok(SemanticHealOutcome {
        status: SemanticHealStatus::ValidationFailed,
        provider_id: ctx.provider.provider_id().to_string(),
        model_id: state.last_model_id,
        request_id: ctx.request_id.to_string(),
        rounds_used: ctx.config.max_heal_rounds,
        cumulative_tokens: state.cumulative_tokens,
        traces: state.traces,
        proposed_document: None,
        pass1_document: None,
        applied_patch: None,
        conflicts: Vec::new(),
        validation: state.last_validation,
        last_raw_response_redacted: state.last_raw_redacted,
        prompt_redactions: state.prompt_redactions,
    })
}

fn prepare_run_context(
    req: SemanticHealRequest<'_>,
) -> Result<(HealRunCtx<'_>, crate::healer::EffectiveLongSpecBudget), AiError> {
    let provider_id = req.provider.provider_id().to_string();
    if req.config.max_heal_rounds == 0 || req.config.max_heal_rounds > MAX_ALLOWED_HEAL_ROUNDS {
        return Err(AiError::InvalidInput {
            code: ai_error_codes::INVALID_CONFIG,
            message: format!(
                "max_heal_rounds must be in 1..={MAX_ALLOWED_HEAL_ROUNDS}, got {}",
                req.config.max_heal_rounds
            ),
        });
    }
    for img in &req.config.image_attachments {
        if let Err(err) = img.validate() {
            req.progress.on_progress(AiProgressEvent::new(
                req.request_id,
                provider_id.clone(),
                AiProgressStage::Failed,
                0,
                req.config.max_heal_rounds,
                err.message.clone(),
            ));
            return Err(AiError::InvalidInput {
                code: ai_error_codes::INVALID_IMAGE,
                message: err.message,
            });
        }
    }
    let analysis = analyze_spec(req.user_prompt)?;
    validate_mode_admission(&analysis, req.config.spec_mode)?;
    req.config
        .egress_policy
        .check_provider(req.provider, req.config.model.as_deref())?;

    let has_images = !req.config.image_attachments.is_empty();
    let tier_hints = analysis.recommended_max_hints();
    let effective_max_hints = if has_images {
        req.config
            .max_catalog_hints
            .max(VISION_MIN_CATALOG_HINTS)
            .max(tier_hints)
    } else {
        req.config.max_catalog_hints.max(tier_hints)
    };
    let caps = req.provider.capabilities();
    let budget = compute_effective_long_spec_budget(
        analysis.tier,
        req.config.max_output_tokens,
        has_images,
        &caps,
        &req.config.egress_policy,
        &req.config.admission_policy,
        req.config.deadline_ms,
    );
    let hints = select_catalog_hints_for_request(
        req.registry,
        req.user_prompt,
        req.base_doc,
        req.page_id,
        &req.selection,
        effective_max_hints,
        has_images,
    );
    let clock = req
        .config
        .clock
        .clone()
        .unwrap_or_else(MonotonicClock::platform_start);

    Ok((
        HealRunCtx {
            provider: req.provider,
            registry: req.registry,
            base_doc: req.base_doc,
            page_id: req.page_id,
            user_prompt: req.user_prompt,
            selection: req.selection,
            request_id: req.request_id,
            config: req.config,
            cancel: req.cancel,
            progress: req.progress,
            provider_id,
            has_images,
            effective_max_output_tokens: budget.effective_output_tokens,
            effective_max_context_bytes: budget.effective_max_context_bytes,
            clock,
            hints,
            validator: ArchitectureValidator::new(req.registry),
            redactor: Redactor::new(),
        },
        budget,
    ))
}

async fn execute_round(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    round: u8,
) -> Result<RoundOutcome, AiError> {
    check_round_preconditions(ctx, state, round)?;
    let response = call_provider_round(ctx, state, round).await?;

    let added = usage_token_count(&response.usage);
    state.cumulative_tokens = state.budget_tracker.record_tokens(added);
    state
        .budget_tracker
        .record_elapsed_and_check("post_provider", ctx.elapsed_ms())?;
    state.last_model_id = response.model_id.clone();
    let (redacted_raw, _) = ctx.redactor.redact_text(&response.content);
    state.last_raw_redacted = Some(redacted_raw);

    ctx.emit(
        AiProgressStage::Parsing,
        round,
        format!(
            "Parsing structured topology patch (round {round}/{})...",
            ctx.config.max_heal_rounds
        ),
    );

    let mut patch = match extract_and_parse_wire_patch(&response.content) {
        Ok(p) => p,
        Err(err) => {
            record_round_error(
                ctx,
                state,
                RoundFailure {
                    round,
                    usage: &response.usage,
                    outcome: HealRoundOutcome::WireParseFailed,
                    code: err.code(),
                    message: err.to_string(),
                    progress_prefix: "Wire parser rejected output",
                },
            );
            return Ok(RoundOutcome::RetryNextRound);
        }
    };
    canonicalize_patch_catalog_refs(&mut patch, ctx.registry);

    let candidate = match apply_topology_patch(ctx.base_doc, &patch) {
        Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
        Ok(PatchApplyOutcome::Conflict { conflict }) => {
            return Ok(RoundOutcome::Done(Box::new(build_conflict_outcome(
                ctx, state, round, &response, patch, conflict,
            ))));
        }
        Err(p2a_schema::SchemaError::ValidationFailed { report }) => {
            record_validation_report_errors(ctx, state, round, response.usage, report);
            return Ok(RoundOutcome::RetryNextRound);
        }
        Err(err) => {
            record_round_error(
                ctx,
                state,
                RoundFailure {
                    round,
                    usage: &response.usage,
                    outcome: HealRoundOutcome::ValidationFailed,
                    code: "AI_PATCH_APPLY_ERROR",
                    message: err.to_string(),
                    progress_prefix: "Patch apply error",
                },
            );
            return Ok(RoundOutcome::RetryNextRound);
        }
    };

    validate_and_finalize_round(ctx, state, round, response, patch, candidate).await
}

fn check_round_preconditions(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    round: u8,
) -> Result<(), AiError> {
    if ctx.cancel.is_cancelled() {
        ctx.emit(
            AiProgressStage::Failed,
            round,
            "Operation cancelled".to_string(),
        );
        return Err(AiError::Cancelled);
    }
    if let Err(err) = state
        .budget_tracker
        .check_pre_round(&format!("round_{round}"), ctx.elapsed_ms())
    {
        ctx.emit(AiProgressStage::Failed, round, err.to_string());
        return Err(err);
    }
    Ok(())
}

async fn call_provider_round(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    round: u8,
) -> Result<AiCompletionResponse, AiError> {
    let round_req_id = format!("{}-r{round}", ctx.request_id);
    let (completion_req, redaction_report) = build_completion_request(PromptBuildInput {
        request_id: &round_req_id,
        model: ctx.config.model.clone(),
        user_prompt: ctx.user_prompt,
        document: ctx.base_doc,
        page_id: ctx.page_id,
        selection: ctx.selection.clone(),
        catalog_hints: ctx.hints.clone(),
        validation_errors: state.feedback_errors.clone(),
        heal_round: round,
        max_output_tokens: ctx.effective_max_output_tokens,
        max_context_bytes: ctx.effective_max_context_bytes,
        image_attachments: ctx.config.image_attachments.clone(),
        visual_edge_audit: false,
    })?;
    if round == 1 {
        state.prompt_redactions = redaction_report.redacted_count;
    }

    if round > 1 {
        ctx.emit(
            AiProgressStage::SelfHealing,
            round,
            format!(
                "Self-healing round {round}/{} with {}...",
                ctx.config.max_heal_rounds, ctx.provider_id
            ),
        );
    }
    ctx.emit(
        AiProgressStage::CallingProvider,
        round,
        format!(
            "Calling {} (round {round}/{})...",
            ctx.provider_id, ctx.config.max_heal_rounds
        ),
    );

    let response = match complete_structured_with_progress(
        ctx.provider,
        completion_req,
        ctx.request_id,
        ctx.cancel,
        ctx.progress,
        round,
        ctx.config.max_heal_rounds,
    )
    .await
    {
        Ok(resp) => resp,
        Err(source) => {
            if source.category == PortErrorCategory::Cancelled || ctx.cancel.is_cancelled() {
                ctx.emit(
                    AiProgressStage::Failed,
                    round,
                    "Operation cancelled".to_string(),
                );
                return Err(AiError::Cancelled);
            }
            ctx.emit(
                AiProgressStage::Failed,
                round,
                format!("Provider {} failed: {}", ctx.provider_id, source.code),
            );
            return Err(AiError::Provider {
                code: ai_error_codes::PROVIDER_ERROR,
                source,
            });
        }
    };
    if ctx.cancel.is_cancelled() {
        ctx.emit(
            AiProgressStage::Failed,
            round,
            "Operation cancelled".to_string(),
        );
        return Err(AiError::Cancelled);
    }
    Ok(response)
}

async fn validate_and_finalize_round(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    round: u8,
    response: AiCompletionResponse,
    patch: TopologyPatch,
    candidate: ArchitectureDocument,
) -> Result<RoundOutcome, AiError> {
    ctx.emit(
        AiProgressStage::Validating,
        round,
        format!(
            "Validating AWS scopes and architecture rules (round {round}/{})...",
            ctx.config.max_heal_rounds
        ),
    );
    let base_is_empty = ctx
        .base_doc
        .pages
        .iter()
        .find(|p| p.id == ctx.page_id)
        .is_some_and(|p| p.topology.containers.is_empty() && p.topology.nodes.is_empty());
    let candidate_is_empty = candidate
        .pages
        .iter()
        .find(|p| p.id == ctx.page_id)
        .is_some_and(|p| p.topology.containers.is_empty() && p.topology.nodes.is_empty());
    if ctx.has_images && base_is_empty && candidate_is_empty {
        record_round_error(
            ctx,
            state,
            RoundFailure {
                round,
                usage: &response.usage,
                outcome: HealRoundOutcome::ValidationFailed,
                code: AI_VISION_EMPTY_EXTRACTION_CODE,
                message: "Vision reconstruction returned an empty topology (0 containers, 0 nodes) on an empty starter page; inspect the attached diagram image and emit the full add_container, add_node, and add_edge operations in TopologyPatch v1.".to_string(),
                progress_prefix: "Empty vision extraction",
            },
        );
        return Ok(RoundOutcome::RetryNextRound);
    }

    let val_report = ctx
        .validator
        .validate(&candidate, ctx.config.validator_options);
    if val_report.has_errors() {
        record_validation_report_errors(ctx, state, round, response.usage, val_report);
        return Ok(RoundOutcome::RetryNextRound);
    }
    let warning_count = val_report.warnings().count();

    let mut pass1 = Pass1Candidate {
        round,
        provider_id: response.provider_id,
        usage: response.usage,
        warning_count,
        candidate,
        patch,
        val_report,
    };
    if ctx.has_images {
        match run_vision_audit_if_needed(ctx, state, pass1).await? {
            VisionAuditResult::Finalized(outcome) => return Ok(RoundOutcome::Done(outcome)),
            VisionAuditResult::UsePass1(updated) => pass1 = *updated,
        }
    }

    let final_warning_count = pass1
        .val_report
        .issues
        .iter()
        .filter(|i| i.severity == Severity::Warning)
        .count();
    state.traces.push(HealRoundTrace {
        round: pass1.round,
        outcome: HealRoundOutcome::Passed,
        error_count: 0,
        warning_count: final_warning_count,
        usage: pass1.usage,
    });
    Ok(RoundOutcome::Done(Box::new(state.take_ready_outcome(
        pass1.provider_id,
        ctx.request_id,
        pass1.round,
        pass1.candidate,
        pass1.patch,
        pass1.val_report,
    ))))
}

fn record_validation_report_errors(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    round: u8,
    usage: TokenUsage,
    report: ValidationReport,
) {
    let err_count = report.errors().count().max(1);
    let warning_count = report.warnings().count();
    state.traces.push(HealRoundTrace {
        round,
        outcome: HealRoundOutcome::ValidationFailed,
        error_count: err_count,
        warning_count,
        usage,
    });
    state.feedback_errors = report.errors().take(12).cloned().collect();
    state.last_validation = report;
    if round < ctx.config.max_heal_rounds {
        ctx.emit(
            AiProgressStage::SelfHealing,
            round,
            format!(
                "Found {err_count} validation error(s); preparing self-healing round {}/{}...",
                round + 1,
                ctx.config.max_heal_rounds
            ),
        );
    }
}

struct RoundFailure<'a> {
    round: u8,
    usage: &'a TokenUsage,
    outcome: HealRoundOutcome,
    code: &'a str,
    message: String,
    progress_prefix: &'a str,
}

fn record_round_error(ctx: &HealRunCtx<'_>, state: &mut HealLoopState, fail: RoundFailure<'_>) {
    let issue = ValidationIssue {
        code: fail.code.to_string(),
        severity: Severity::Error,
        path: "$".to_string(),
        message: fail.message,
    };
    state.last_validation = ValidationReport {
        issues: vec![issue.clone()],
    };
    state.traces.push(HealRoundTrace {
        round: fail.round,
        outcome: fail.outcome,
        error_count: 1,
        warning_count: 0,
        usage: fail.usage.clone(),
    });
    state.feedback_errors = vec![issue];
    if fail.round < ctx.config.max_heal_rounds {
        ctx.emit(
            AiProgressStage::SelfHealing,
            fail.round,
            format!(
                "{}; scheduling self-healing round {}/{}...",
                fail.progress_prefix,
                fail.round + 1,
                ctx.config.max_heal_rounds
            ),
        );
    }
}

fn build_conflict_outcome(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    round: u8,
    response: &AiCompletionResponse,
    patch: TopologyPatch,
    conflict: p2a_schema::patch::PatchConflict,
) -> SemanticHealOutcome {
    state.traces.push(HealRoundTrace {
        round,
        outcome: HealRoundOutcome::EditGateConflict,
        error_count: 1,
        warning_count: 0,
        usage: response.usage.clone(),
    });
    ctx.emit(
        AiProgressStage::Failed,
        round,
        "Edit Gate conflict detected against base topology fingerprint".to_string(),
    );
    SemanticHealOutcome {
        status: SemanticHealStatus::Conflict,
        provider_id: response.provider_id.clone(),
        model_id: state.last_model_id.clone(),
        request_id: ctx.request_id.to_string(),
        rounds_used: round,
        cumulative_tokens: state.cumulative_tokens,
        traces: std::mem::take(&mut state.traces),
        proposed_document: None,
        pass1_document: None,
        applied_patch: Some(patch),
        conflicts: vec![conflict],
        validation: ValidationReport::default(),
        last_raw_response_redacted: state.last_raw_redacted.take(),
        prompt_redactions: state.prompt_redactions,
    }
}
