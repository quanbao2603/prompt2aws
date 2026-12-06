//! Stage-2 page-scoped bounded synthesizer & multi-page deterministic merger (`B7-1`).

use p2a_catalog::CatalogRegistry;
use p2a_ports::{AiProviderPort, CancellationCheck, PortErrorCategory};
use p2a_schema::{
    apply_topology_patch, fingerprint_topology, AiSelection, ArchitectureDocument,
    ArchitecturePage, CatalogSnapshotRef, DocumentMeta, FlowDirection, PatchApplyOutcome, Severity,
    Topology, TopologyPatch, ValidationIssue,
};
use p2a_security_core::{sanitize_untrusted_context, Redactor};
use p2a_validator::ArchitectureValidator;

use crate::context::select_catalog_hints_for_request;
use crate::error::{ai_error_codes, AiError};
use crate::healer::{
    canonicalize_patch_catalog_refs, usage_token_count, MonotonicBudgetTracker, MonotonicClock,
    SemanticHealConfig,
};
use crate::long_spec::analyzer::SpecAnalysis;
use crate::long_spec::blueprint::{ArchitectureBlueprint, PlannedPage};
use crate::parser::extract_and_parse_wire_patch;
use crate::progress::{
    complete_structured_with_progress, AiProgressEvent, AiProgressSink, AiProgressStage,
};
use crate::prompt::{
    build_completion_request, PromptBuildInput, SCOPED_PAGE_SYNTHESIS_NOTE,
    TRUNCATION_RECOVERY_NOTE,
};

const MAX_PAGE_PASSES: u8 = 3;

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
    mut input: PlannerInput<'_>,
) -> Result<(ArchitectureDocument, Vec<String>), AiError> {
    let total_pages = input.blueprint.pages.len();
    let mut pages = Vec::with_capacity(total_pages);
    let mut warnings = Vec::new();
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
        input.progress.on_progress(AiProgressEvent::new(
            input.document_id,
            provider_id.clone(),
            AiProgressStage::SynthesizingPage,
            page_num,
            max_num,
            format!(
                "Synthesizing Page {}/{total_pages}: {} ({})...",
                idx + 1,
                planned.page_name,
                planned.page_id
            ),
        ));

        let (page, page_warnings) = synthesize_single_page(&mut input, planned, idx + 1).await?;
        warnings.extend(page_warnings);
        pages.push(page);

        if input.cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        input
            .tracker
            .record_elapsed_and_check(&format!("{stage_tag}_done"), input.clock.elapsed_ms())?;
    }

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
            catalog_ref: Some(CatalogSnapshotRef {
                catalog_id: p2a_schema::AWS_CATALOG_ID.to_string(),
                schema_version: input.registry.catalog().schema_version,
                content_hash: input.registry.catalog().content_hash.clone(),
            }),
            tags: Vec::new(),
        },
        pages,
        profiles: Default::default(),
        extensions: Default::default(),
    };
    Ok((doc, warnings))
}

async fn synthesize_single_page(
    input: &mut PlannerInput<'_>,
    planned: &PlannedPage,
    page_ordinal: usize,
) -> Result<(ArchitecturePage, Vec<String>), AiError> {
    let scoped_prompt = build_scoped_page_prompt(
        input.prompt,
        input.analysis,
        input.blueprint,
        planned,
        input.tracker.budget.effective_max_context_bytes,
    );
    let mut scratch_doc = build_scratch_doc(input.document_id, input.document_title, planned);
    let hint_limit = input.analysis.recommended_max_hints();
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
    let mut feedback_errors: Vec<ValidationIssue> = Vec::new();
    let mut truncated_note = false;
    let mut checkpoint_page: Option<ArchitecturePage> = None;
    let mut checkpoint_digest: Option<String> = None;
    let mut warnings = Vec::new();
    let mut last_err: Option<AiError> = None;

    for pass in 1..=MAX_PAGE_PASSES {
        if input.cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        input.tracker.check_pre_round(
            &format!("page_{}_pass_{pass}", planned.page_id),
            input.clock.elapsed_ms(),
        )?;

        let prompt_for_pass = if truncated_note {
            format!("{scoped_prompt}{SCOPED_PAGE_SYNTHESIS_NOTE}{TRUNCATION_RECOVERY_NOTE}")
        } else {
            format!("{scoped_prompt}{SCOPED_PAGE_SYNTHESIS_NOTE}")
        };

        let round_req_id = format!("{}-p{page_ordinal}-r{pass}", input.document_id);
        let (completion_req, _) = build_completion_request(PromptBuildInput {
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
            Ok(p) => p,
            Err(err) => {
                truncated_note = err.code() == ai_error_codes::RESPONSE_TRUNCATED;
                feedback_errors = vec![ValidationIssue {
                    code: err.code().to_string(),
                    severity: Severity::Error,
                    path: "$".to_string(),
                    message: err.to_string(),
                }];
                last_err = Some(err);
                continue;
            }
        };

        if patch.target_page_id != planned.page_id {
            let err = AiError::WireContract {
                code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                message: format!(
                    "page synthesis patch targeted '{}' instead of scoped page '{}'",
                    patch.target_page_id, planned.page_id
                ),
            };
            feedback_errors = vec![ValidationIssue {
                code: err.code().to_string(),
                severity: Severity::Error,
                path: "$.target_page_id".to_string(),
                message: err.to_string(),
            }];
            last_err = Some(err);
            continue;
        }

        canonicalize_patch_catalog_refs(&mut patch, input.registry);
        let candidate_doc = match apply_topology_patch(&scratch_doc, &patch) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
            Ok(PatchApplyOutcome::Conflict { .. }) => {
                let err = AiError::WireContract {
                    code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                    message: format!("edit gate conflict on page '{}'", planned.page_id),
                };
                last_err = Some(err);
                continue;
            }
            Err(err) => {
                feedback_errors = vec![ValidationIssue {
                    code: "AI_PATCH_APPLY_ERROR".to_string(),
                    severity: Severity::Error,
                    path: "$".to_string(),
                    message: err.to_string(),
                }];
                last_err = Some(AiError::WireContract {
                    code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
                    message: err.to_string(),
                });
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
            errs.push(ValidationIssue {
                code: "AI_EMPTY_PAGE_SYNTHESIS".to_string(),
                severity: Severity::Error,
                path: "$.operations".to_string(),
                message: "page synthesis produced 0 service nodes; emit add_container, add_node, and add_edge operations for expected services".to_string(),
            });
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
            return Ok((page, warnings));
        }

        if let Some(p) = candidate_doc
            .pages
            .first()
            .filter(|p| !p.topology.nodes.is_empty())
        {
            if let Ok(fp) = fingerprint_topology(&candidate_doc) {
                checkpoint_digest = Some(fp);
                checkpoint_page = Some(p.clone());
            }
        }
        feedback_errors = errs.into_iter().take(12).collect();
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
        return Ok((cp, warnings));
    }

    let _ = &mut scratch_doc;
    Err(last_err.unwrap_or_else(|| AiError::WireContract {
        code: ai_error_codes::WIRE_CONTRACT_VIOLATION,
        message: format!("failed synthesizing page '{}'", planned.page_id),
    }))
}

fn build_scoped_page_prompt(
    prompt: &str,
    analysis: &SpecAnalysis,
    blueprint: &ArchitectureBlueprint,
    planned: &PlannedPage,
    max_context_bytes: usize,
) -> String {
    let redactor = Redactor::new();
    let cap = max_context_bytes.max(4096) / 2;
    let mut out = format!(
        "TARGET PAGE: {} ({}) | FOCUS: {}\nEXPECTED SERVICES: [{}]\n",
        planned.page_id,
        planned.page_name,
        planned.tier_focus,
        planned.estimated_services.join(", ")
    );

    let reqs: Vec<String> = blueprint
        .requirements
        .iter()
        .filter(|r| r.target_page_id == planned.page_id)
        .map(|r| {
            format!(
                "- {} ({:?}): {} [services: {}]",
                r.id,
                r.priority,
                r.title,
                r.expected_services.join(", ")
            )
        })
        .collect();
    if !reqs.is_empty() {
        out.push_str("REQUIREMENTS FOR THIS PAGE:\n");
        for line in reqs {
            if out.len() + line.len() + 1 < cap {
                out.push_str(&line);
                out.push('\n');
            }
        }
    }

    let mut boundaries: Vec<String> = planned.shared_boundary_refs.clone();
    for link in &blueprint.cross_page_links {
        if link.from_page == planned.page_id || link.to_page == planned.page_id {
            boundaries.push(format!(
                "{}:{} -> {}:{} ({})",
                link.from_page, link.from_service, link.to_page, link.to_service, link.protocol
            ));
        }
    }
    if !boundaries.is_empty() {
        out.push_str(&format!(
            "CROSS-PAGE BOUNDARY METADATA (DO NOT CREATE CROSS-PAGE EDGES): [{}]\n",
            boundaries.join("; ")
        ));
    }

    out.push_str("SCOPED SPEC SECTIONS:\n");
    for &sec_idx in &planned.section_indices {
        if let Some(sec) = analysis.sections.get(sec_idx) {
            let (clean, _) = redactor.redact_text(sec.slice(prompt));
            let bounded = sanitize_untrusted_context(&clean, 2400);
            let block = format!("### [{}] {}\n{}\n", sec.index, sec.heading, bounded);
            if out.len() + block.len() > cap {
                break;
            }
            out.push_str(&block);
        }
    }
    out
}

fn build_scratch_doc(doc_id: &str, title: &str, planned: &PlannedPage) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: doc_id.to_string(),
            title: title.to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![ArchitecturePage {
            id: planned.page_id.clone(),
            name: planned.page_name.clone(),
            direction: FlowDirection::Lr,
            profiles: Vec::new(),
            topology: Topology::default(),
            layout_overrides: Default::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: Default::default(),
    }
}
