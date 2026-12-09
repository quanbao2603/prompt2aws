//! Validation feedback recording, round failure traces, and Edit Gate conflict outcomes.

use p2a_ports::{AiCompletionResponse, TokenUsage};
use p2a_schema::{Severity, TopologyPatch, ValidationIssue, ValidationReport};
use p2a_validator::validator_codes;

use crate::error::AiError;
use crate::healer::{
    HealLoopState, HealRoundOutcome, HealRoundTrace, HealRunCtx, Pass1Candidate, ReadyOutcomeInput,
    SemanticHealOutcome, SemanticHealStatus,
};
use crate::progress::AiProgressStage;

use super::RoundOutcome;

const MAX_FEEDBACK_ISSUES: usize = 12;
const MAX_FEEDBACK_WARNINGS: usize = 4;
pub(super) const MAX_QUALITY_FEEDBACK_WARNINGS: usize = 8;
const HIGH_SIGNAL_WARNING_CODES: &[&str] = &[
    validator_codes::BP_MIXED_EXTERNAL_CONTAINER,
    validator_codes::BP_CW_LOGS_TO_ALARM_WITHOUT_FILTER,
    validator_codes::BP_PLURAL_IAM_SINGLE_TARGET,
    validator_codes::BP_ORCHESTRATOR_MISSING_EVIDENCE_READ,
];

pub(super) fn collect_high_signal_warnings(
    report: &ValidationReport,
    limit: usize,
) -> Vec<ValidationIssue> {
    report
        .warnings()
        .filter(|w| HIGH_SIGNAL_WARNING_CODES.contains(&w.code.as_str()))
        .take(limit)
        .cloned()
        .collect()
}

pub(super) fn count_high_signal_warnings(report: &ValidationReport) -> usize {
    report
        .warnings()
        .filter(|w| HIGH_SIGNAL_WARNING_CODES.contains(&w.code.as_str()))
        .count()
}

pub(super) struct RoundFailure<'a> {
    pub(super) round: u8,
    pub(super) usage: &'a TokenUsage,
    pub(super) outcome: HealRoundOutcome,
    pub(super) code: &'a str,
    pub(super) message: String,
    pub(super) progress_prefix: &'a str,
}

pub(super) fn record_validation_report_errors(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    round: u8,
    usage: TokenUsage,
    report: ValidationReport,
) {
    let has_blocking_errors = report.has_errors();
    let err_count = report.errors().count().max(1);
    let warning_count = report.warnings().count();
    state.traces.push(HealRoundTrace {
        round,
        outcome: HealRoundOutcome::ValidationFailed,
        error_count: err_count,
        warning_count,
        usage,
    });
    let mut feedback: Vec<ValidationIssue> =
        report.errors().take(MAX_FEEDBACK_ISSUES).cloned().collect();
    if has_blocking_errors && feedback.len() < MAX_FEEDBACK_ISSUES {
        let warning_budget = (MAX_FEEDBACK_ISSUES - feedback.len()).min(MAX_FEEDBACK_WARNINGS);
        feedback.extend(collect_high_signal_warnings(&report, warning_budget));
    }
    state.feedback_errors = feedback;
    state.last_validation = report;
    if state.ready_snapshot.is_none() && round < ctx.config.max_heal_rounds {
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

pub(super) fn record_round_error(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    fail: RoundFailure<'_>,
) {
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
    if state.ready_snapshot.is_none() && fail.round < ctx.config.max_heal_rounds {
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

pub(super) fn build_conflict_outcome(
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
        normalization_report: None,
        last_raw_response_redacted: state.last_raw_redacted.take(),
        prompt_redactions: state.prompt_redactions,
    }
}

fn pass1_outcome_input<'a>(pass1: Pass1Candidate, request_id: &'a str) -> ReadyOutcomeInput<'a> {
    ReadyOutcomeInput {
        provider_id: pass1.provider_id,
        request_id,
        rounds_used: pass1.round,
        document: pass1.candidate,
        patch: pass1.patch,
        validation: pass1.val_report,
        normalization_report: Some(pass1.norm_report),
    }
}

pub(super) fn finalize_valid_pass_or_refine(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    round: u8,
    pass1: Pass1Candidate,
) -> Result<RoundOutcome, AiError> {
    let final_warning_count = pass1
        .val_report
        .issues
        .iter()
        .filter(|i| i.severity == Severity::Warning)
        .count();
    let high_signal_count = count_high_signal_warnings(&pass1.val_report);
    state.traces.push(HealRoundTrace {
        round: pass1.round,
        outcome: HealRoundOutcome::Passed,
        error_count: 0,
        warning_count: final_warning_count,
        usage: pass1.usage.clone(),
    });

    if let Some(prev_high_signal) = state
        .ready_snapshot
        .as_ref()
        .map(|s| s.high_signal_warning_count)
    {
        if high_signal_count < prev_high_signal {
            state.ready_snapshot = None;
            let input = pass1_outcome_input(pass1, ctx.request_id);
            return Ok(RoundOutcome::Done(Box::new(
                state.take_ready_outcome(input),
            )));
        }
        if let Some(fallback) = state.finalize_ready_snapshot() {
            return Ok(RoundOutcome::Done(Box::new(fallback)));
        }
    }

    let max_total = state.budget_tracker.budget.max_total_tokens;
    let within_token_budget = max_total == 0 || state.cumulative_tokens < max_total;
    if !ctx.has_images
        && round == 1
        && ctx.config.max_heal_rounds >= 2
        && high_signal_count > 0
        && within_token_budget
    {
        state.feedback_errors =
            collect_high_signal_warnings(&pass1.val_report, MAX_QUALITY_FEEDBACK_WARNINGS);
        let input = pass1_outcome_input(pass1, ctx.request_id);
        state.ready_snapshot = Some(state.build_ready_snapshot(input, high_signal_count));
        ctx.emit(
            AiProgressStage::SelfHealing,
            round,
            format!(
                "Found {high_signal_count} high-signal architectural quality warning(s); preparing quality refinement round {}/{}...",
                round + 1,
                ctx.config.max_heal_rounds
            ),
        );
        return Ok(RoundOutcome::RetryNextRound);
    }

    let input = pass1_outcome_input(pass1, ctx.request_id);
    Ok(RoundOutcome::Done(Box::new(
        state.take_ready_outcome(input),
    )))
}
