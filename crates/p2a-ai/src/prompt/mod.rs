//! Structured prompt builder using `p2a_schema::build_ai_wire_request` + `Redactor`.

mod distill;
mod distill_extract;
mod distill_render;
mod intent;
mod summarizer;
mod templates;

use p2a_ports::{AiCompletionRequest, AiImageAttachment};
use p2a_schema::{
    build_ai_wire_request, AiSelection, ArchitectureDocument, CatalogHint, Severity,
    ValidationIssue,
};
use p2a_security_core::{RedactionReport, Redactor};

use crate::error::{ai_error_codes, AiError};
use summarizer::{sanitize_wire_strings, summarize_large_topology_context};
use templates::{
    build_heal_note, build_selection_focus_note, build_system_prompt_for_intent, build_vision_note,
};

pub use distill::{
    distill_spec_deterministic, distill_spec_with_progress, DistillMode, DistillSpecInput,
    DistillSpecOutcome, DistillSpecResult, DISTILL_DEFAULT_MAX_OUTPUT_TOKENS,
    DISTILL_SPEC_SYSTEM_PROMPT, MAX_DISTILL_BRIEF_BYTES, MAX_DISTILL_DETECTED_SERVICES,
};
pub use intent::{classify_build_intent, BuildIntentDecision, BuildIntentInput};
pub use summarizer::LARGE_TOPOLOGY_NODE_THRESHOLD;
pub use templates::{
    classify_workload_intent, WorkloadIntent, BLUEPRINT_DECOMPOSITION_PROMPT,
    FEW_SHOT_GENERATE_MULTI_TIER_EXAMPLE, FEW_SHOT_TOPOLOGY_PATCH_EXAMPLE,
    FEW_SHOT_VISUAL_EDGE_AUDIT_EXAMPLE, SCOPED_PAGE_SYNTHESIS_NOTE, SYSTEM_PROMPT_VERSION,
    TRUNCATION_RECOVERY_NOTE,
};

const MAX_CONTEXT_JSON_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct PromptBuildInput<'a> {
    pub request_id: &'a str,
    pub model: Option<String>,
    pub user_prompt: &'a str,
    pub document: &'a ArchitectureDocument,
    pub page_id: &'a str,
    pub selection: AiSelection,
    pub catalog_hints: Vec<CatalogHint>,
    pub validation_errors: Vec<ValidationIssue>,
    pub heal_round: u8,
    pub max_output_tokens: u32,
    pub max_context_bytes: usize,
    pub image_attachments: Vec<AiImageAttachment>,
    pub visual_edge_audit: bool,
}

/// Builds a redacted, coordinate-free `AiCompletionRequest` strictly via `AiWireRequest`.
pub fn build_completion_request(
    input: PromptBuildInput<'_>,
) -> Result<(AiCompletionRequest, RedactionReport), AiError> {
    if input.user_prompt.trim().is_empty() {
        return Err(AiError::InvalidInput {
            code: ai_error_codes::EMPTY_PROMPT,
            message: "user prompt must not be empty".to_string(),
        });
    }

    let validated_images = normalize_image_attachments(&input.image_attachments)?;
    let redactor = Redactor::new();
    let (clean_prompt, mut redaction) = redactor.redact_text(input.user_prompt.trim());

    let (wire_json, is_empty_generate) =
        build_redacted_wire_json(&input, &redactor, &mut redaction)?;

    let mut intent = classify_workload_intent(input.user_prompt, input.document, input.page_id);
    if input.validation_errors.iter().any(|issue| {
        issue.code.contains("ORCHESTRATOR")
            || issue.code.contains("SECRET_EDGE")
            || issue.code.contains("EVIDENCE_READ")
            || issue.code.contains("MIXED_EXTERNAL")
    }) {
        intent = WorkloadIntent::EventDrivenAutomation;
    }
    let system_prompt = build_system_prompt_for_intent(
        input.visual_edge_audit,
        is_empty_generate,
        !validated_images.is_empty(),
        intent,
    );
    let selection_note = build_selection_focus_note(&input.selection);
    let vision_note = build_vision_note(input.visual_edge_audit, validated_images.len());
    let is_quality_refinement = input.heal_round > 1
        && !input.validation_errors.is_empty()
        && input
            .validation_errors
            .iter()
            .all(|i| i.severity == Severity::Warning);
    let prev_truncated = input.heal_round > 1
        && input
            .validation_errors
            .iter()
            .any(|e| e.code == ai_error_codes::RESPONSE_TRUNCATED);
    let prev_wire_retry =
        input.heal_round > 1 && !is_quality_refinement && !input.validation_errors.is_empty();
    let heal_note = build_heal_note(
        input.visual_edge_audit,
        input.heal_round,
        !validated_images.is_empty(),
        is_quality_refinement,
        prev_truncated,
    );

    let (temperature_tenths, expect_json) = if prev_truncated {
        (
            match input.heal_round {
                2 => 3,
                _ => 5,
            },
            false,
        )
    } else if prev_wire_retry {
        (
            match input.heal_round {
                2 => 2,
                _ => 3,
            },
            true,
        )
    } else {
        (1, true)
    };

    let user_prompt = format!(
        "USER REQUEST:\n{clean_prompt}{selection_note}{vision_note}{heal_note}\n\nWIRE CONTEXT (JSON):\n{wire_json}"
    );

    Ok((
        AiCompletionRequest {
            request_id: input.request_id.to_string(),
            model: input.model,
            system_prompt,
            user_prompt,
            max_output_tokens: input.max_output_tokens,
            temperature_tenths,
            expect_json,
            image_attachments: validated_images,
            reasoning_effort: None,
        },
        redaction,
    ))
}

fn normalize_image_attachments(
    attachments: &[AiImageAttachment],
) -> Result<Vec<AiImageAttachment>, AiError> {
    let mut out = Vec::with_capacity(attachments.len());
    for img in attachments {
        let normalized = img.normalized().map_err(|err| AiError::InvalidInput {
            code: ai_error_codes::INVALID_IMAGE,
            message: err.message,
        })?;
        out.push(normalized);
    }
    Ok(out)
}

fn build_redacted_wire_json(
    input: &PromptBuildInput<'_>,
    redactor: &Redactor,
    redaction: &mut RedactionReport,
) -> Result<(String, bool), AiError> {
    let wire = build_ai_wire_request(
        input.document,
        input.page_id,
        input.request_id,
        input.selection.clone(),
        input.catalog_hints.clone(),
        input.validation_errors.clone(),
    )
    .map_err(|err| AiError::InvalidInput {
        code: ai_error_codes::PAGE_NOT_FOUND,
        message: err.to_string(),
    })?;

    let is_empty_generate = wire.topology.containers.is_empty() && wire.topology.nodes.is_empty();

    let mut wire_val = serde_json::to_value(&wire).map_err(|err| AiError::InvalidInput {
        code: ai_error_codes::SCHEMA_ERROR,
        message: err.to_string(),
    })?;
    summarize_large_topology_context(&mut wire_val, &input.selection);
    let wire_redaction = redactor.redact_json_value(&mut wire_val);
    sanitize_wire_strings(&mut wire_val);
    redaction.redacted_count += wire_redaction.redacted_count;
    for cat in wire_redaction.categories {
        if !redaction.categories.contains(&cat) {
            redaction.categories.push(cat);
        }
    }

    let wire_json = serde_json::to_string(&wire_val).map_err(|err| AiError::InvalidInput {
        code: ai_error_codes::SCHEMA_ERROR,
        message: err.to_string(),
    })?;
    let context_budget = if input.max_context_bytes == 0 {
        MAX_CONTEXT_JSON_BYTES
    } else {
        input.max_context_bytes.min(MAX_CONTEXT_JSON_BYTES)
    };
    if wire_json.len() > context_budget {
        return Err(AiError::InvalidInput {
            code: ai_error_codes::BUDGET_EXCEEDED,
            message: format!(
                "AI wire context exceeds maximum budget ({} > {} bytes)",
                wire_json.len(),
                context_budget
            ),
        });
    }
    Ok((wire_json, is_empty_generate))
}
