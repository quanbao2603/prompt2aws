//! Validation feedback recording, round failure traces, and Edit Gate conflict outcomes.

use p2a_ports::{AiCompletionResponse, TokenUsage};
use p2a_schema::{Severity, TopologyPatch, ValidationIssue, ValidationReport};
use p2a_validator::validator_codes;

use crate::healer::{
    HealLoopState, HealRoundOutcome, HealRoundTrace, HealRunCtx, SemanticHealOutcome,
    SemanticHealStatus,
};
use crate::progress::AiProgressStage;

const MAX_FEEDBACK_ISSUES: usize = 12;
const MAX_FEEDBACK_WARNINGS: usize = 4;
const HIGH_SIGNAL_WARNING_CODES: &[&str] = &[
    validator_codes::BP_MIXED_EXTERNAL_CONTAINER,
    validator_codes::BP_CW_LOGS_TO_ALARM_WITHOUT_FILTER,
    validator_codes::BP_PLURAL_IAM_SINGLE_TARGET,
];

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
        feedback.extend(
            report
                .warnings()
                .filter(|w| HIGH_SIGNAL_WARNING_CODES.contains(&w.code.as_str()))
                .take(warning_budget)
                .cloned(),
        );
    }
    state.feedback_errors = feedback;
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
