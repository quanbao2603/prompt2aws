//! Bounded semantic self-healing loop orchestration (`AGENTS.md` §7.2 & §12).

mod diagnostics;
mod repair;
mod surgical;

use p2a_schema::ValidationReport;
use p2a_security_core::Redactor;
use p2a_validator::ArchitectureValidator;

use crate::context::select_catalog_hints_for_request;
use crate::error::{ai_error_codes, AiError};
use crate::healer::{
    compute_effective_long_spec_budget, HealLoopState, HealRunCtx, MonotonicBudgetTracker,
    MonotonicClock, SemanticHealOutcome, SemanticHealRequest, SemanticHealStatus,
    MAX_ALLOWED_HEAL_ROUNDS,
};
use crate::long_spec::{analyze_spec, validate_mode_admission};
use crate::progress::{AiProgressEvent, AiProgressStage};

use repair::execute_round;

const VISION_MIN_CATALOG_HINTS: usize = 96;

pub(super) enum RoundOutcome {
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
        ready_snapshot: None,
    };

    for round in 1..=ctx.config.max_heal_rounds {
        let in_quality_refinement = state.ready_snapshot.is_some();
        match execute_round(&ctx, &mut state, round).await {
            Ok(RoundOutcome::Done(outcome)) => {
                if in_quality_refinement && outcome.status != SemanticHealStatus::ReadyForApproval {
                    if let Some(fallback) = state.finalize_ready_snapshot() {
                        return Ok(fallback);
                    }
                }
                return Ok(*outcome);
            }
            Ok(RoundOutcome::RetryNextRound) => {
                if in_quality_refinement {
                    if let Some(fallback) = state.finalize_ready_snapshot() {
                        return Ok(fallback);
                    }
                }
            }
            Err(AiError::Cancelled) => return Err(AiError::Cancelled),
            Err(err) => {
                if in_quality_refinement {
                    if let Some(fallback) = state.finalize_ready_snapshot() {
                        return Ok(fallback);
                    }
                }
                return Err(err);
            }
        }
    }

    if let Some(fallback) = state.finalize_ready_snapshot() {
        return Ok(fallback);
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
        normalization_report: None,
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
