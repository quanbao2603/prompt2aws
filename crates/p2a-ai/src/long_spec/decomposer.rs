//! Stage-1 pure specification decomposer producing a validated `ArchitectureBlueprint`
//! with bounded section summaries and safe `SinglePageStaged` fallback (`B7-1`).

use std::collections::BTreeSet;

use p2a_catalog::CatalogRegistry;
use p2a_ports::{AiCompletionRequest, AiProviderPort, CancellationCheck, PortErrorCategory};
use p2a_schema::{AiSelection, ArchitectureDocument, CatalogHint};
use p2a_security_core::{sanitize_untrusted_context, Redactor};
use sha2::{Digest, Sha256};

use crate::context::select_catalog_hints_for_request;
use crate::error::{ai_error_codes, AiError};
use crate::healer::{
    usage_token_count, MonotonicBudgetTracker, MonotonicClock, SemanticHealConfig,
};
use crate::long_spec::analyzer::{LongSpecMode, SpecAnalysis};
use crate::long_spec::blueprint::{
    parse_and_validate_blueprint, validate_and_normalize_blueprint, ArchitectureBlueprint,
    BlueprintSourceSection, PlannedPage, RequirementPriority, SpecRequirement, MAX_BLUEPRINT_PAGES,
    MAX_BLUEPRINT_REQUIREMENTS,
};
use crate::long_spec::phrase_matcher::match_bilingual_aws_services;
use crate::progress::{
    complete_structured_with_progress, AiProgressEvent, AiProgressSink, AiProgressStage,
};
use crate::prompt::{BLUEPRINT_DECOMPOSITION_PROMPT, TRUNCATION_RECOVERY_NOTE};

const MAX_BLUEPRINT_ATTEMPTS: u8 = 3;
const MAX_SECTION_EXCERPT_CHARS: usize = 320;

pub fn build_blueprint_source_sections(
    prompt: &str,
    analysis: &SpecAnalysis,
) -> (Vec<BlueprintSourceSection>, String) {
    let redactor = Redactor::new();
    let sections: Vec<BlueprintSourceSection> = analysis
        .sections
        .iter()
        .map(|sec| {
            let slice = sec.slice(prompt);
            let (clean, _) = redactor.redact_text(slice);
            let sha256 = hex::encode(Sha256::digest(clean.as_bytes()));
            BlueprintSourceSection {
                index: sec.index,
                heading: sanitize_untrusted_context(&redactor.redact_text(&sec.heading).0, 80),
                byte_start: sec.byte_start,
                byte_end: sec.byte_end,
                sha256,
            }
        })
        .collect();
    let manifest_bytes = serde_json::to_vec(&sections).unwrap_or_default();
    let manifest_digest = hex::encode(Sha256::digest(&manifest_bytes));
    (sections, manifest_digest)
}

pub struct DecomposeInput<'a> {
    pub provider: &'a dyn AiProviderPort,
    pub registry: &'a CatalogRegistry,
    pub prompt: &'a str,
    pub analysis: &'a SpecAnalysis,
    pub source_sections: &'a [BlueprintSourceSection],
    pub request_id: &'a str,
    pub config: &'a SemanticHealConfig,
    pub max_pages: usize,
    pub max_requirements: usize,
    pub tracker: &'a mut MonotonicBudgetTracker,
    pub clock: &'a MonotonicClock,
    pub cancel: &'a dyn CancellationCheck,
    pub progress: &'a dyn AiProgressSink,
}

impl std::fmt::Debug for DecomposeInput<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DecomposeInput")
            .field("provider", &self.provider.provider_id())
            .field("request_id", &self.request_id)
            .finish()
    }
}

pub async fn decompose_spec_to_blueprint(
    input: DecomposeInput<'_>,
) -> Result<(ArchitectureBlueprint, bool), AiError> {
    let page_cap = input.max_pages.clamp(1, MAX_BLUEPRINT_PAGES);
    let req_cap = input.max_requirements.clamp(1, MAX_BLUEPRINT_REQUIREMENTS);

    if input.config.spec_mode == LongSpecMode::SinglePage {
        let bp = build_single_page_fallback_blueprint(
            input.prompt,
            input.analysis,
            input.source_sections,
            req_cap,
            "Single-page mode blueprint",
        )?;
        return Ok((bp, false));
    }

    let empty_doc = empty_scratch_doc();
    let hint_limit = input.analysis.recommended_max_hints();
    let hints = select_catalog_hints_for_request(
        input.registry,
        input.prompt,
        &empty_doc,
        "page_main",
        &AiSelection::default(),
        hint_limit,
        false,
    );
    let summary_payload = build_bounded_section_summary(
        input.prompt,
        input.analysis,
        input.source_sections,
        &hints,
        page_cap,
        req_cap,
        input.tracker.budget.effective_max_context_bytes,
    );

    let provider_id = input.provider.provider_id().to_string();
    let mut recovery_feedback = String::new();
    let mut prev_truncated = false;
    let mut last_rejection: Option<(String, String)> = None;
    for attempt in 1..=MAX_BLUEPRINT_ATTEMPTS {
        if input.cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        input
            .tracker
            .check_pre_round(&format!("blueprint_r{attempt}"), input.clock.elapsed_ms())?;
        input.progress.on_progress(AiProgressEvent::new(
            input.request_id,
            provider_id.clone(),
            AiProgressStage::DecomposingBlueprint,
            attempt,
            MAX_BLUEPRINT_ATTEMPTS,
            format!("Decomposing specification into ArchitectureBlueprint (attempt {attempt}/{MAX_BLUEPRINT_ATTEMPTS})..."),
        ));

        let user_prompt = if recovery_feedback.is_empty() {
            summary_payload.clone()
        } else {
            format!("{summary_payload}\n\nRECOVERY FEEDBACK:\n{recovery_feedback}")
        };
        let (temperature_tenths, expect_json) = if attempt > 1 && prev_truncated {
            (
                match attempt {
                    2 => 3,
                    _ => 5,
                },
                false,
            )
        } else {
            (1, true)
        };
        let req = AiCompletionRequest {
            request_id: format!("{}-bp-{attempt}", input.request_id),
            model: input.config.model.clone(),
            system_prompt: BLUEPRINT_DECOMPOSITION_PROMPT.to_string(),
            user_prompt,
            max_output_tokens: input.tracker.budget.stage_budget_tokens.max(1024),
            temperature_tenths,
            expect_json,
            image_attachments: Vec::new(),
            reasoning_effort: None,
        };

        let resp = match complete_structured_with_progress(
            input.provider,
            req,
            input.request_id,
            input.cancel,
            input.progress,
            attempt,
            MAX_BLUEPRINT_ATTEMPTS,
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
        input
            .tracker
            .record_elapsed_and_check("blueprint_post", input.clock.elapsed_ms())?;

        match parse_and_validate_blueprint(&resp.content, input.source_sections, page_cap, req_cap)
        {
            Ok(bp) => return Ok((bp, false)),
            Err(err) => {
                prev_truncated = err.code() == ai_error_codes::RESPONSE_TRUNCATED;
                let note = if prev_truncated {
                    TRUNCATION_RECOVERY_NOTE
                } else {
                    ""
                };
                let (clean_err, _) = Redactor::new().redact_text(&err.to_string());
                last_rejection = Some((err.code().to_string(), clean_err));
                recovery_feedback =
                    format!("Previous attempt rejected ({}): {}{note}", err.code(), err);
            }
        }
    }

    let mut fallback = build_single_page_fallback_blueprint(
        input.prompt,
        input.analysis,
        input.source_sections,
        req_cap,
        "SinglePageStaged fallback after blueprint validation failures",
    )?;
    if let Some((code, msg)) = last_rejection {
        let note = sanitize_untrusted_context(&format!("Last rejection [{code}]: {msg}"), 160);
        fallback.assumptions.push(note);
        validate_and_normalize_blueprint(&mut fallback, input.source_sections, 1, req_cap)?;
    }
    Ok((fallback, true))
}

pub fn build_single_page_fallback_blueprint(
    prompt: &str,
    analysis: &SpecAnalysis,
    source_sections: &[BlueprintSourceSection],
    max_requirements: usize,
    summary: &str,
) -> Result<ArchitectureBlueprint, AiError> {
    let req_cap = max_requirements.clamp(1, MAX_BLUEPRINT_REQUIREMENTS);
    let mut requirements = Vec::new();
    let mut all_services = BTreeSet::new();

    for sec in &analysis.sections {
        if requirements.len() >= req_cap {
            break;
        }
        let svcs = match_bilingual_aws_services(sec.slice(prompt));
        for s in &svcs {
            all_services.insert(s.clone());
        }
        let id = format!("REQ-{:02}", requirements.len() + 1);
        let title = if sec.heading.trim().is_empty() {
            format!("Section {}", sec.index + 1)
        } else {
            sec.heading.clone()
        };
        requirements.push(SpecRequirement {
            id,
            title,
            priority: RequirementPriority::Hard,
            section_hint: Some(sec.index),
            expected_services: svcs.into_iter().take(8).collect(),
            target_page_id: "page_main".to_string(),
        });
    }
    if requirements.is_empty() {
        requirements.push(SpecRequirement {
            id: "REQ-01".to_string(),
            title: "Primary architecture".to_string(),
            priority: RequirementPriority::Hard,
            section_hint: Some(0),
            expected_services: Vec::new(),
            target_page_id: "page_main".to_string(),
        });
    }

    let fallback_section_indices: Vec<usize> = if source_sections.is_empty() {
        analysis.sections.iter().map(|s| s.index).collect()
    } else {
        source_sections.iter().map(|s| s.index).collect()
    };

    let mut bp = ArchitectureBlueprint {
        project_summary: summary.to_string(),
        requirements,
        pages: vec![PlannedPage {
            page_id: "page_main".to_string(),
            page_name: "Main Architecture".to_string(),
            tier_focus: "SinglePageStaged".to_string(),
            section_indices: fallback_section_indices,
            estimated_services: all_services.into_iter().take(45).collect(),
            shared_boundary_refs: Vec::new(),
        }],
        cross_page_links: Vec::new(),
        source_sections: source_sections.to_vec(),
        assumptions: vec![
            "Fallback SinglePageStaged blueprint constructed from section manifest".to_string(),
        ],
        ambiguities: Vec::new(),
        unknown_services: Vec::new(),
        blueprint_hash: String::new(),
    };
    validate_and_normalize_blueprint(&mut bp, source_sections, 1, req_cap)?;
    Ok(bp)
}

fn build_bounded_section_summary(
    prompt: &str,
    analysis: &SpecAnalysis,
    source_sections: &[BlueprintSourceSection],
    hints: &[CatalogHint],
    max_pages: usize,
    max_requirements: usize,
    max_context_bytes: usize,
) -> String {
    let redactor = Redactor::new();
    let cap = max_context_bytes.max(4096);
    let mut out = format!(
        "SPEC MANIFEST (source_digest={}, tier={:?}, chars={}, sections={}, max_pages={max_pages}, max_requirements={max_requirements}):\n",
        analysis.source_sha256,
        analysis.tier,
        analysis.char_count,
        source_sections.len()
    );

    let per_sec_chars = if source_sections.len() > 24 {
        120
    } else {
        MAX_SECTION_EXCERPT_CHARS
    };
    for sec in source_sections {
        let raw_slice = analysis
            .sections
            .get(sec.index)
            .map_or("", |s| s.slice(prompt));
        let (clean_slice, _) = redactor.redact_text(raw_slice);
        let excerpt = sanitize_untrusted_context(&clean_slice, per_sec_chars);
        let svcs = match_bilingual_aws_services(raw_slice);
        let line = format!(
            "- section[{}] '{}' ({} chars, sha256={}): services=[{}] | excerpt={}\n",
            sec.index,
            sec.heading,
            raw_slice.chars().count(),
            &sec.sha256[..12.min(sec.sha256.len())],
            svcs.into_iter().take(8).collect::<Vec<_>>().join(", "),
            excerpt
        );
        if out.len() + line.len() + 1024 > cap {
            break;
        }
        out.push_str(&line);
    }

    out.push_str("CATALOG HINTS:\n");
    for h in hints {
        let line = format!("- {} ({})\n", h.slug, h.entry_id);
        if out.len() + line.len() > cap {
            break;
        }
        out.push_str(&line);
    }
    out
}

fn empty_scratch_doc() -> ArchitectureDocument {
    p2a_schema::ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: p2a_schema::DocumentMeta {
            id: "scratch".to_string(),
            title: "Scratch".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: Vec::new(),
        profiles: Default::default(),
        extensions: Default::default(),
    }
}
