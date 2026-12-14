//! Pass-2 Visual Edge Audit for Vision-based diagram reconstructions (`R11` cancellation & token accounting).

mod prompt_builder;
mod response_parser;

use p2a_schema::Severity;

use crate::error::AiError;
use crate::healer::{
    HealLoopState, HealRoundOutcome, HealRoundTrace, HealRunCtx, Pass1Candidate,
    SemanticHealOutcome,
};
use crate::progress::AiProgressStage;

use prompt_builder::{call_pass2_provider, VisionHeuristicsSnapshot};
use response_parser::{build_pass1_fallback_outcome, evaluate_pass2_response};

pub(crate) enum VisionAuditResult {
    /// Pass 2 executed (either succeeded or fell back cleanly to the validated Pass-1 candidate).
    Finalized(Box<SemanticHealOutcome>),
    /// Pass 2 was skipped (not needed or token/round budget exhausted); return Pass 1 with warnings.
    UsePass1(Box<Pass1Candidate>),
}

/// Evaluates Vision connectivity & AWS edge heuristics on a valid Pass-1 candidate and runs
/// an optional bounded Pass-2 surgical Visual Edge Audit when eligible.
pub(crate) async fn run_vision_audit_if_needed(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    mut pass1: Pass1Candidate,
) -> Result<VisionAuditResult, AiError> {
    let snapshot = VisionHeuristicsSnapshot::analyze(&pass1.candidate, ctx.page_id);
    let audit_issues = snapshot.collect_issues(Severity::Error);
    let is_complex_vision = pass1
        .candidate
        .pages
        .iter()
        .find(|p| p.id == ctx.page_id)
        .is_some_and(|p| p.topology.nodes.len() >= 8 && p.topology.edges.len() >= 6);

    let should_run_pass2 =
        pass1.round < ctx.config.max_heal_rounds && (!audit_issues.is_empty() || is_complex_vision);
    let within_budget = state
        .budget_tracker
        .check_pre_round("vision_pass2", ctx.elapsed_ms())
        .is_ok();

    if !(should_run_pass2 && within_budget) {
        pass1
            .val_report
            .issues
            .extend(snapshot.collect_issues(Severity::Warning));
        return Ok(VisionAuditResult::UsePass1(Box::new(pass1)));
    }

    if ctx.cancel.is_cancelled() {
        ctx.emit(
            AiProgressStage::Failed,
            pass1.round,
            "Operation cancelled".to_string(),
        );
        return Err(AiError::Cancelled);
    }

    let round_pass2 = pass1.round + 1;
    state.traces.push(HealRoundTrace {
        round: pass1.round,
        outcome: if audit_issues.is_empty() {
            HealRoundOutcome::Passed
        } else {
            HealRoundOutcome::ValidationFailed
        },
        error_count: audit_issues.len(),
        warning_count: pass1.warning_count,
        usage: pass1.usage.clone(),
    });
    ctx.emit(
        AiProgressStage::SelfHealing,
        pass1.round,
        snapshot.progress_message(),
    );

    let Some(pass2_resp) =
        call_pass2_provider(ctx, &pass1.candidate, round_pass2, audit_issues).await?
    else {
        let outcome = build_pass1_fallback_outcome(ctx, state, pass1, &snapshot, false);
        return Ok(VisionAuditResult::Finalized(Box::new(outcome)));
    };

    let outcome = evaluate_pass2_response(ctx, state, pass1, &snapshot, round_pass2, pass2_resp)?;
    Ok(VisionAuditResult::Finalized(Box::new(outcome)))
}
