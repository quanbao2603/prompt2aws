//! Single self-healing round execution: preconditions, provider call, parse, patch apply, and validation.

use p2a_ports::{AiCompletionResponse, PortErrorCategory};
use p2a_schema::{apply_topology_patch, ArchitectureDocument, PatchApplyOutcome, TopologyPatch};

use crate::budget::usage_token_count;
use crate::error::{ai_error_codes, AiError};
use crate::healer::catalog_canonicalize::canonicalize_patch_catalog_refs;
use crate::healer::topology_hygiene::{
    extract_source_boundary_evidence, normalize_ai_topology_patch, HygieneContext, HygieneMode,
    NormalizationReport,
};
use crate::healer::vision_audit::{run_vision_audit_if_needed, VisionAuditResult};
use crate::healer::{HealLoopState, HealRoundOutcome, HealRunCtx, Pass1Candidate};
use crate::parser::extract_and_parse_wire_patch;
use crate::progress::{complete_structured_with_progress, AiProgressStage};
use crate::prompt::{build_completion_request, PromptBuildInput};
use crate::spec::LongSpecMode;

use super::diagnostics::{
    build_conflict_outcome, enrich_budget_or_deadline_error, finalize_valid_pass_or_refine,
    record_round_error, record_validation_report_errors, RoundFailure,
};
use super::surgical::{apply_quality_refinement_guard_and_merge, working_document};
use super::RoundOutcome;

const AI_VISION_EMPTY_EXTRACTION_CODE: &str = "AI_VISION_EMPTY_EXTRACTION";
const AI_EMPTY_PAGE_SYNTHESIS_CODE: &str = "AI_EMPTY_PAGE_SYNTHESIS";
const AI_EMPTY_TOPOLOGY_PATCH_CODE: &str = "AI_EMPTY_TOPOLOGY_PATCH";

pub(super) async fn execute_round(
    ctx: &HealRunCtx<'_>,
    state: &mut HealLoopState,
    round: u8,
) -> Result<RoundOutcome, AiError> {
    check_round_preconditions(ctx, state, round)?;
    let response = call_provider_round(ctx, state, round).await?;

    let added = usage_token_count(&response.usage);
    state.cumulative_tokens = state.budget_tracker.record_tokens(added);
    if let Err(err) = state
        .budget_tracker
        .record_elapsed_and_check("post_provider", ctx.elapsed_ms())
    {
        let err = enrich_budget_or_deadline_error(err, state, &ctx.redactor);
        if state.ready_snapshot.is_none() {
            ctx.emit(AiProgressStage::Failed, round, err.to_string());
        }
        return Err(err);
    }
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
    let working_doc = working_document(ctx, state);
    let hygiene_ctx = build_hygiene_context(ctx, working_doc);
    let (patch, norm_report) = match normalize_ai_topology_patch(
        working_doc,
        ctx.page_id,
        &patch,
        ctx.registry,
        &hygiene_ctx,
    ) {
        Ok(res) => res,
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
                    progress_prefix: "Patch hygiene error",
                },
            );
            return Ok(RoundOutcome::RetryNextRound);
        }
    };

    let candidate = match apply_topology_patch(working_doc, &patch) {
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

    validate_and_finalize_round(ctx, state, round, response, patch, candidate, norm_report).await
}

fn build_hygiene_context(
    ctx: &HealRunCtx<'_>,
    working_doc: &ArchitectureDocument,
) -> HygieneContext {
    let base_is_empty = working_doc
        .pages
        .iter()
        .find(|p| p.id == ctx.page_id)
        .is_some_and(|p| {
            p.topology.containers.is_empty()
                && p.topology.nodes.is_empty()
                && p.topology.edges.is_empty()
                && p.topology.annotations.is_empty()
        });
    let mode = if ctx.has_images {
        HygieneMode::VisionPass1
    } else if !base_is_empty {
        HygieneMode::PatchEdit
    } else {
        match ctx.config.spec_mode {
            LongSpecMode::Standard => HygieneMode::StandardGenerate,
            LongSpecMode::Auto => HygieneMode::AutoTier,
            LongSpecMode::SinglePage => HygieneMode::StagedSinglePage,
            LongSpecMode::MultiPage => HygieneMode::StagedMultiPage,
        }
    };
    let source_evidence = if mode.allows_boundary_creation() {
        ctx.config
            .source_evidence
            .clone()
            .or_else(|| extract_source_boundary_evidence(ctx.user_prompt, working_doc))
    } else {
        None
    };
    HygieneContext {
        mode,
        peer_supports_edge_description: ctx.config.peer_supports_edge_description,
        source_evidence,
    }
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
        let err = enrich_budget_or_deadline_error(err, state, &ctx.redactor);
        if state.ready_snapshot.is_none() {
            ctx.emit(AiProgressStage::Failed, round, err.to_string());
        }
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
    let working_doc = working_document(ctx, state);
    let (completion_req, redaction_report) = build_completion_request(PromptBuildInput {
        request_id: &round_req_id,
        model: ctx.config.model.clone(),
        user_prompt: ctx.user_prompt,
        document: working_doc,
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
            if state.ready_snapshot.is_none() {
                ctx.emit(
                    AiProgressStage::Failed,
                    round,
                    format!("Provider {} failed: {}", ctx.provider_id, source.code),
                );
            }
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
    norm_report: NormalizationReport,
) -> Result<RoundOutcome, AiError> {
    ctx.emit(
        AiProgressStage::Validating,
        round,
        format!(
            "Validating AWS scopes and architecture rules (round {round}/{})...",
            ctx.config.max_heal_rounds
        ),
    );
    let working_doc = working_document(ctx, state);
    let base_is_empty = working_doc
        .pages
        .iter()
        .find(|p| p.id == ctx.page_id)
        .is_some_and(|p| p.topology.containers.is_empty() && p.topology.nodes.is_empty());
    let candidate_is_empty = candidate
        .pages
        .iter()
        .find(|p| p.id == ctx.page_id)
        .is_some_and(|p| p.topology.containers.is_empty() && p.topology.nodes.is_empty());
    let r1_had_nodes = state.ready_snapshot.as_ref().is_some_and(|snap| {
        snap.outcome
            .proposed_document
            .as_ref()
            .is_some_and(|d| d.pages.iter().any(|p| !p.topology.nodes.is_empty()))
    });
    if r1_had_nodes && (candidate_is_empty || patch.operations.is_empty()) {
        record_round_error(
            ctx,
            state,
            RoundFailure {
                round,
                usage: &response.usage,
                outcome: HealRoundOutcome::ValidationFailed,
                code: "AI_QUALITY_EMPTY_REGRESSION",
                message: "Quality refinement produced an empty page (0 containers, 0 nodes, or 0 operations); falling back to validated Round 1 topology.".to_string(),
                progress_prefix: "Empty refinement regression",
            },
        );
        return Ok(RoundOutcome::RetryNextRound);
    }
    if base_is_empty && candidate_is_empty {
        let (code, message, progress_prefix) = if ctx.has_images {
            (
                AI_VISION_EMPTY_EXTRACTION_CODE,
                "Vision reconstruction returned an empty topology (0 containers, 0 nodes) on an empty starter page; inspect the attached diagram image and emit the full add_container, add_node, and add_edge operations in TopologyPatch v1.".to_string(),
                "Empty vision extraction",
            )
        } else {
            (
                AI_EMPTY_PAGE_SYNTHESIS_CODE,
                "AI returned an empty topology (0 containers, 0 nodes, 0 operations) on an empty starter page; NEVER return \"operations\": [] — emit the complete add_container, add_node, and add_edge operations in TopologyPatch v1 matching the user's architecture specification.".to_string(),
                "Empty topology generation",
            )
        };
        record_round_error(
            ctx,
            state,
            RoundFailure {
                round,
                usage: &response.usage,
                outcome: HealRoundOutcome::ValidationFailed,
                code,
                message,
                progress_prefix,
            },
        );
        return Ok(RoundOutcome::RetryNextRound);
    }
    if !base_is_empty && patch.operations.is_empty() {
        record_round_error(
            ctx,
            state,
            RoundFailure {
                round,
                usage: &response.usage,
                outcome: HealRoundOutcome::ValidationFailed,
                code: AI_EMPTY_TOPOLOGY_PATCH_CODE,
                message: "AI returned an empty no-op TopologyPatch (0 operations) with no architecture changes; emit concrete add_*, update_*, delete_*, or move_node_parent operations matching the user request.".to_string(),
                progress_prefix: "Empty topology patch",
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
        norm_report,
    };
    if ctx.has_images {
        match run_vision_audit_if_needed(ctx, state, pass1).await? {
            VisionAuditResult::Finalized(outcome) => return Ok(RoundOutcome::Done(outcome)),
            VisionAuditResult::UsePass1(updated) => pass1 = *updated,
        }
    }

    let usage_for_guard = pass1.usage.clone();
    let (pass1, r1_document) = match apply_quality_refinement_guard_and_merge(ctx, state, pass1) {
        Ok(res) => res,
        Err(reason) => {
            record_round_error(
                ctx,
                state,
                RoundFailure {
                    round,
                    usage: &usage_for_guard,
                    outcome: HealRoundOutcome::ValidationFailed,
                    code: "AI_QUALITY_REFINEMENT_REGRESSION",
                    message: reason,
                    progress_prefix: "Quality refinement regression",
                },
            );
            return Ok(RoundOutcome::RetryNextRound);
        }
    };

    finalize_valid_pass_or_refine(ctx, state, round, pass1, r1_document)
}
