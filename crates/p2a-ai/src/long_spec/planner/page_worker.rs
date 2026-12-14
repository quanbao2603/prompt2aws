//! Single-page bounded healing worker used by `planner/parallel.rs` (`CORE-P2-1`).

use p2a_ports::PortErrorCategory;
use p2a_schema::{
    apply_topology_patch, fingerprint_topology, AiSelection, ArchitecturePage, PatchApplyOutcome,
    Severity, TopologyPatch, ValidationIssue,
};
use p2a_validator::ArchitectureValidator;

use crate::context::select_catalog_hints_for_request;
use crate::error::{ai_error_codes, AiError};
use crate::healer::{
    canonicalize_patch_catalog_refs, extract_source_boundary_evidence, normalize_ai_topology_patch,
    usage_token_count, HygieneContext, NormalizationReport,
};
use crate::long_spec::blueprint::PlannedPage;
use crate::parser::extract_and_parse_wire_patch;
use crate::progress::complete_structured_with_progress;
use crate::prompt::{build_completion_request, PromptBuildInput};

use super::budget::{empty_page_issue, wire_err, PassHistoryRecorder, MAX_PAGE_PASSES};
use super::parallel::{
    check_pre_round_locked, record_tokens_and_elapsed_locked, PageSynthesisOutcome,
    SharedPageContext,
};
use super::sections::{build_page_pass_prompt, build_scoped_page_prompt, build_scratch_doc};

pub(super) async fn synthesize_single_page(
    ctx: &SharedPageContext<'_>,
    planned: &PlannedPage,
    page_ordinal: usize,
) -> Result<PageSynthesisOutcome, AiError> {
    let scoped_prompt = build_scoped_page_prompt(
        ctx.prompt,
        ctx.analysis,
        ctx.blueprint,
        planned,
        ctx.effective_max_context_bytes,
    );
    let mut scratch_doc = build_scratch_doc(ctx.document_id, ctx.document_title, planned);
    let hint_limit = ctx.analysis.recommended_max_hints().min(32);
    let hints = select_catalog_hints_for_request(
        ctx.registry,
        &scoped_prompt,
        &scratch_doc,
        &planned.page_id,
        &AiSelection::default(),
        hint_limit,
        false,
    );
    let validator = ArchitectureValidator::new(ctx.registry);
    let mut history = PassHistoryRecorder::new();
    let mut feedback_errors: Vec<ValidationIssue> = Vec::new();
    let mut truncated_note = false;
    let mut checkpoint_page: Option<ArchitecturePage> = None;
    let mut checkpoint_digest: Option<String> = None;
    let mut checkpoint_report: Option<NormalizationReport> = None;
    let mut checkpoint_err_count: usize = usize::MAX;
    let mut warnings = Vec::new();
    let mut last_err: Option<AiError> = None;
    let source_evidence = ctx
        .config
        .source_evidence
        .clone()
        .or_else(|| extract_source_boundary_evidence(ctx.prompt, &scratch_doc));

    for pass in 1..=MAX_PAGE_PASSES {
        if ctx.cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        check_pre_round_locked(
            ctx,
            &format!("page_{}_pass_{pass}", planned.page_id),
            ctx.clock.elapsed_ms(),
        )?;

        let prompt_for_pass = build_page_pass_prompt(
            pass,
            MAX_PAGE_PASSES,
            &scoped_prompt,
            planned,
            &feedback_errors,
            truncated_note,
        );

        let round_req_id = format!("{}-p{page_ordinal}-r{pass}", ctx.document_id);
        let (mut completion_req, _) = build_completion_request(PromptBuildInput {
            request_id: &round_req_id,
            model: ctx.config.model.clone(),
            user_prompt: &prompt_for_pass,
            document: &scratch_doc,
            page_id: &planned.page_id,
            selection: AiSelection::default(),
            catalog_hints: hints.clone(),
            validation_errors: feedback_errors.clone(),
            heal_round: pass,
            max_output_tokens: ctx.stage_budget_tokens,
            max_context_bytes: ctx.effective_max_context_bytes,
            image_attachments: Vec::new(),
            visual_edge_audit: false,
        })?;
        if pass > 1 {
            completion_req.temperature_tenths = match pass {
                2 => 3,
                _ => 5,
            };
            if truncated_note {
                completion_req.expect_json = false;
            }
        }

        let resp = match complete_structured_with_progress(
            ctx.provider,
            completion_req,
            ctx.document_id,
            ctx.cancel,
            ctx.progress,
            pass,
            MAX_PAGE_PASSES,
        )
        .await
        {
            Ok(r) => r,
            Err(source) => {
                if source.category == PortErrorCategory::Cancelled || ctx.cancel.is_cancelled() {
                    return Err(AiError::Cancelled);
                }
                return Err(AiError::Provider {
                    code: ai_error_codes::PROVIDER_ERROR,
                    source,
                });
            }
        };

        record_tokens_and_elapsed_locked(
            ctx,
            usage_token_count(&resp.usage),
            &format!("page_{}_post_{pass}", planned.page_id),
            ctx.clock.elapsed_ms(),
        )?;

        let mut patch: TopologyPatch = match extract_and_parse_wire_patch(&resp.content) {
            Ok(p) => {
                truncated_note = false;
                p
            }
            Err(err) => {
                truncated_note = err.code() == ai_error_codes::RESPONSE_TRUNCATED;
                feedback_errors = history.push_single(pass, err.code(), "$", err.to_string());
                last_err = Some(err);
                continue;
            }
        };

        if patch.target_page_id != planned.page_id {
            let msg = format!(
                "page synthesis patch targeted '{}' instead of scoped page '{}'",
                patch.target_page_id, planned.page_id
            );
            feedback_errors = history.push_single(
                pass,
                ai_error_codes::WIRE_CONTRACT_VIOLATION,
                "$.target_page_id",
                msg.clone(),
            );
            last_err = Some(wire_err(msg));
            continue;
        }

        canonicalize_patch_catalog_refs(&mut patch, ctx.registry);
        let hygiene_ctx = HygieneContext {
            mode: ctx.hygiene_mode,
            peer_supports_edge_description: ctx.config.peer_supports_edge_description,
            source_evidence: source_evidence.clone(),
        };
        let (patch, norm_report) = match normalize_ai_topology_patch(
            &scratch_doc,
            &planned.page_id,
            &patch,
            ctx.registry,
            &hygiene_ctx,
        ) {
            Ok(res) => res,
            Err(err) => {
                feedback_errors =
                    history.push_single(pass, "AI_PATCH_APPLY_ERROR", "$", err.to_string());
                last_err = Some(wire_err(err.to_string()));
                continue;
            }
        };
        let candidate_doc = match apply_topology_patch(&scratch_doc, &patch) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
            Ok(PatchApplyOutcome::Conflict { conflict }) => {
                let fp = fingerprint_topology(&scratch_doc)
                    .unwrap_or_else(|_| conflict.current_fingerprint.clone().unwrap_or_default());
                let msg = format!(
                    "{}; expected base_topology_fingerprint='{fp}'",
                    conflict.message
                );
                feedback_errors =
                    history.push_single(pass, &conflict.code, "$.base_topology_fingerprint", msg);
                last_err = Some(wire_err(format!(
                    "edit gate conflict on page '{}'",
                    planned.page_id
                )));
                continue;
            }
            Err(p2a_schema::SchemaError::ValidationFailed { report }) => {
                let mut out: Vec<ValidationIssue> = report.errors().take(12).cloned().collect();
                let count = report.errors().count();
                feedback_errors = if out.is_empty() {
                    history.push_single(
                        pass,
                        "AI_PATCH_APPLY_ERROR",
                        "$",
                        format!("schema validation failed with {count} error(s)"),
                    )
                } else {
                    history.push_issues(pass, "SCHEMA_VALIDATION_FAILED", &out);
                    if out.iter().any(|i| i.code == "SCHEMA_DUPLICATE_ID") && out.len() < 12 {
                        out.push(ValidationIssue {
                            code: "AI_UNIQUE_ID_HINT".to_string(),
                            severity: Severity::Error,
                            path: "$.operations".to_string(),
                            message: "Container, node, and edge IDs share one namespace; rename any duplicate node/container ID.".to_string(),
                        });
                    }
                    out
                };
                last_err = Some(wire_err(format!(
                    "page '{}' schema validation failed with {count} error(s)",
                    planned.page_id
                )));
                continue;
            }
            Err(err) => {
                feedback_errors =
                    history.push_single(pass, "AI_PATCH_APPLY_ERROR", "$", err.to_string());
                last_err = Some(wire_err(err.to_string()));
                continue;
            }
        };

        let val_report = validator.validate(&candidate_doc, ctx.config.validator_options);
        let mut errs: Vec<ValidationIssue> = val_report
            .issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .cloned()
            .collect();
        let has_nodes = candidate_doc
            .pages
            .first()
            .is_some_and(|p| !p.topology.nodes.is_empty());
        if !has_nodes {
            errs.push(empty_page_issue(&patch, &candidate_doc, &history.redactor));
        }
        if errs.is_empty() {
            let page =
                candidate_doc
                    .pages
                    .into_iter()
                    .next()
                    .ok_or_else(|| AiError::InvalidInput {
                        code: ai_error_codes::PAGE_NOT_FOUND,
                        message: format!("missing synthesized page '{}'", planned.page_id),
                    })?;
            return Ok((page, warnings, norm_report));
        }

        if errs.len() <= checkpoint_err_count {
            if let Some(p) = candidate_doc
                .pages
                .first()
                .filter(|p| !p.topology.nodes.is_empty())
            {
                if let Ok(fp) = fingerprint_topology(&candidate_doc) {
                    checkpoint_digest = Some(fp);
                    checkpoint_page = Some(p.clone());
                    checkpoint_report = Some(norm_report);
                    checkpoint_err_count = errs.len();
                }
            }
        }
        feedback_errors = errs.into_iter().take(12).collect();
        history.push_issues(pass, ai_error_codes::SCHEMA_ERROR, &feedback_errors);
        last_err = Some(AiError::WireContract {
            code: ai_error_codes::SCHEMA_ERROR,
            message: format!(
                "page '{}' validation failed after pass {pass}",
                planned.page_id
            ),
        });
    }

    if let Some(cp) = checkpoint_page {
        warnings.push(format!(
            "Page '{}' rolled back to partial checkpoint ({}) with unresolved validation warnings",
            planned.page_id,
            checkpoint_digest.unwrap_or_default()
        ));
        return Ok((
            cp,
            warnings,
            checkpoint_report.unwrap_or_else(|| NormalizationReport::new(ctx.hygiene_mode)),
        ));
    }

    let _ = &mut scratch_doc;
    let joined_history = history.entries.join(" || ");
    let base_err = last_err
        .unwrap_or_else(|| wire_err(format!("failed synthesizing page '{}'", planned.page_id)));
    Err(match base_err {
        AiError::WireContract { code, message } if !joined_history.is_empty() => {
            AiError::WireContract {
                code,
                message: format!("{message} | history: {joined_history}"),
            }
        }
        other => other,
    })
}
