//! Stage-2 page-scoped bounded synthesizer & multi-page deterministic merger (`B7-1`).

mod budget;
mod sections;

use p2a_catalog::CatalogRegistry;
use p2a_ports::{AiProviderPort, CancellationCheck, PortErrorCategory};
use p2a_schema::{
    apply_topology_patch, fingerprint_topology, AiSelection, ArchitectureDocument,
    ArchitecturePage, CatalogSnapshotRef, DocumentMeta, PatchApplyOutcome, Severity, TopologyPatch,
    ValidationIssue,
};
use p2a_validator::ArchitectureValidator;

use crate::context::select_catalog_hints_for_request;
use crate::error::{ai_error_codes, AiError};
use crate::healer::{
    canonicalize_patch_catalog_refs, extract_source_boundary_evidence, normalize_ai_topology_patch,
    usage_token_count, HygieneContext, HygieneMode, MonotonicBudgetTracker, MonotonicClock,
    NormalizationReport, SemanticHealConfig,
};
use crate::long_spec::analyzer::SpecAnalysis;
use crate::long_spec::blueprint::{ArchitectureBlueprint, PlannedPage};
use crate::parser::extract_and_parse_wire_patch;
use crate::progress::{
    complete_structured_with_progress, AiProgressEvent, AiProgressSink, AiProgressStage,
};
use crate::prompt::{build_completion_request, PromptBuildInput};

use budget::{
    empty_page_issue, resolve_planner_hygiene_mode, wire_err, PassHistoryRecorder, MAX_PAGE_PASSES,
};
use sections::{build_page_pass_prompt, build_scoped_page_prompt, build_scratch_doc};

pub struct PlannerInput<'a> {
    pub provider: &'a dyn AiProviderPort,
    pub registry: &'a CatalogRegistry,
    pub document_id: &'a str,
    pub document_title: &'a str,
    pub prompt: &'a str,
    pub analysis: &'a SpecAnalysis,
    pub blueprint: &'a ArchitectureBlueprint,
    pub config: &'a SemanticHealConfig,
    pub tracker: &'a mut MonotonicBudgetTracker,
    pub clock: &'a MonotonicClock,
    pub cancel: &'a dyn CancellationCheck,
    pub progress: &'a dyn AiProgressSink,
}

impl std::fmt::Debug for PlannerInput<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlannerInput")
            .field("provider", &self.provider.provider_id())
            .field("document_id", &self.document_id)
            .finish()
    }
}

pub async fn synthesize_blueprint_pages(
    input: PlannerInput<'_>,
) -> Result<(ArchitectureDocument, Vec<String>), AiError> {
    let (doc, warnings, _) = synthesize_blueprint_pages_with_report(input).await?;
    Ok((doc, warnings))
}

pub async fn synthesize_blueprint_pages_with_report(
    mut input: PlannerInput<'_>,
) -> Result<(ArchitectureDocument, Vec<String>, NormalizationReport), AiError> {
    let total_pages = input.blueprint.pages.len();
    let mut pages = Vec::with_capacity(total_pages);
    let mut warnings = Vec::new();
    let mode = resolve_planner_hygiene_mode(input.blueprint, input.config);
    let mut aggregate_report = NormalizationReport::new(mode);
    let provider_id = input.provider.provider_id().to_string();

    for (idx, planned) in input.blueprint.pages.iter().enumerate() {
        if input.cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        let stage_tag = format!("synthesize_page_{}", planned.page_id);
        input
            .tracker
            .check_pre_round(&stage_tag, input.clock.elapsed_ms())?;
        let page_num = u8::try_from(idx + 1).unwrap_or(u8::MAX);
        let max_num = u8::try_from(total_pages).unwrap_or(u8::MAX);
        let msg = format!(
            "Synthesizing Page {}/{total_pages}: {} ({})...",
            idx + 1,
            planned.page_name,
            planned.page_id
        );
        input.progress.on_progress(AiProgressEvent::new(
            input.document_id,
            provider_id.clone(),
            AiProgressStage::SynthesizingPage,
            page_num,
            max_num,
            msg,
        ));
        let (page, page_warnings, page_report) =
            synthesize_single_page(&mut input, planned, idx + 1, mode).await?;
        warnings.extend(page_warnings);
        aggregate_report.merge_from(page_report);
        pages.push(page);
        if input.cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        input
            .tracker
            .record_elapsed_and_check(&format!("{stage_tag}_done"), input.clock.elapsed_ms())?;
    }
    let catalog_ref = Some(CatalogSnapshotRef {
        catalog_id: p2a_schema::AWS_CATALOG_ID.to_string(),
        schema_version: input.registry.catalog().schema_version,
        content_hash: input.registry.catalog().content_hash.clone(),
    });
    let doc = ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: input.document_id.to_string(),
            title: input.document_title.to_string(),
            description: Some(input.blueprint.project_summary.clone()),
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref,
            tags: Vec::new(),
        },
        pages,
        profiles: Default::default(),
        extensions: Default::default(),
    };
    Ok((doc, warnings, aggregate_report))
}

async fn synthesize_single_page(
    input: &mut PlannerInput<'_>,
    planned: &PlannedPage,
    page_ordinal: usize,
    hygiene_mode: HygieneMode,
) -> Result<(ArchitecturePage, Vec<String>, NormalizationReport), AiError> {
    let scoped_prompt = build_scoped_page_prompt(
        input.prompt,
        input.analysis,
        input.blueprint,
        planned,
        input.tracker.budget.effective_max_context_bytes,
    );
    let mut scratch_doc = build_scratch_doc(input.document_id, input.document_title, planned);
    let hint_limit = input.analysis.recommended_max_hints().min(32);
    let hints = select_catalog_hints_for_request(
        input.registry,
        &scoped_prompt,
        &scratch_doc,
        &planned.page_id,
        &AiSelection::default(),
        hint_limit,
        false,
    );
    let validator = ArchitectureValidator::new(input.registry);
    let mut history = PassHistoryRecorder::new();
    let mut feedback_errors: Vec<ValidationIssue> = Vec::new();
    let mut truncated_note = false;
    let mut checkpoint_page: Option<ArchitecturePage> = None;
    let mut checkpoint_digest: Option<String> = None;
    let mut checkpoint_report: Option<NormalizationReport> = None;
    let mut checkpoint_err_count: usize = usize::MAX;
    let mut warnings = Vec::new();
    let mut last_err: Option<AiError> = None;
    let source_evidence = input
        .config
        .source_evidence
        .clone()
        .or_else(|| extract_source_boundary_evidence(input.prompt, &scratch_doc));

    for pass in 1..=MAX_PAGE_PASSES {
        if input.cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        input.tracker.check_pre_round(
            &format!("page_{}_pass_{pass}", planned.page_id),
            input.clock.elapsed_ms(),
        )?;

        let prompt_for_pass = build_page_pass_prompt(
            pass,
            MAX_PAGE_PASSES,
            &scoped_prompt,
            planned,
            &feedback_errors,
            truncated_note,
        );

        let round_req_id = format!("{}-p{page_ordinal}-r{pass}", input.document_id);
        let (mut completion_req, _) = build_completion_request(PromptBuildInput {
            request_id: &round_req_id,
            model: input.config.model.clone(),
            user_prompt: &prompt_for_pass,
            document: &scratch_doc,
            page_id: &planned.page_id,
            selection: AiSelection::default(),
            catalog_hints: hints.clone(),
            validation_errors: feedback_errors.clone(),
            heal_round: pass,
            max_output_tokens: input.tracker.budget.stage_budget_tokens,
            max_context_bytes: input.tracker.budget.effective_max_context_bytes,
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
            input.provider,
            completion_req,
            input.document_id,
            input.cancel,
            input.progress,
            pass,
            MAX_PAGE_PASSES,
        )
        .await
        {
            Ok(r) => r,
            Err(source) => {
                if source.category == PortErrorCategory::Cancelled || input.cancel.is_cancelled() {
                    return Err(AiError::Cancelled);
                }
                return Err(AiError::Provider {
                    code: ai_error_codes::PROVIDER_ERROR,
                    source,
                });
            }
        };

        input.tracker.record_tokens(usage_token_count(&resp.usage));
        input.tracker.record_elapsed_and_check(
            &format!("page_{}_post_{pass}", planned.page_id),
            input.clock.elapsed_ms(),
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

        canonicalize_patch_catalog_refs(&mut patch, input.registry);
        let hygiene_ctx = HygieneContext {
            mode: hygiene_mode,
            peer_supports_edge_description: input.config.peer_supports_edge_description,
            source_evidence: source_evidence.clone(),
        };
        let (patch, norm_report) = match normalize_ai_topology_patch(
            &scratch_doc,
            &planned.page_id,
            &patch,
            input.registry,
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

        let val_report = validator.validate(&candidate_doc, input.config.validator_options);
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
            checkpoint_report.unwrap_or_else(|| NormalizationReport::new(hygiene_mode)),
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
