//! Structured prompt builder using `p2a_schema::build_ai_wire_request` + `Redactor`.

use p2a_ports::AiCompletionRequest;
use p2a_schema::{
    build_ai_wire_request, AiSelection, ArchitectureDocument, CatalogHint, ValidationIssue,
};
use p2a_security::{sanitize_untrusted_context, RedactionReport, Redactor};

use crate::error::{ai_error_codes, AiError};

pub const SYSTEM_PROMPT_VERSION: &str = "p2a-ai-prompt/1";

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

    let redactor = Redactor::new();
    let (clean_prompt, mut redaction) = redactor.redact_text(input.user_prompt.trim());

    let wire = build_ai_wire_request(
        input.document,
        input.page_id,
        input.request_id,
        input.selection,
        input.catalog_hints,
        input.validation_errors.clone(),
    )
    .map_err(|err| AiError::InvalidInput {
        code: ai_error_codes::PAGE_NOT_FOUND,
        message: err.to_string(),
    })?;

    let mut wire_val = serde_json::to_value(&wire).map_err(|err| AiError::InvalidInput {
        code: ai_error_codes::SCHEMA_ERROR,
        message: err.to_string(),
    })?;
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

    let system_prompt = format!(
        "You are prompt2aws semantic architecture assistant ({SYSTEM_PROMPT_VERSION}).\n\
Return ONLY a single valid JSON object conforming to `TopologyPatch` v1.\n\
HARD RULES:\n\
1. NEVER emit coordinates or layout fields (`x`, `y`, `w`, `h`, `width`, `height`, `waypoints`, `source_port`, `target_port`, `layout_overrides`, `raw_xml`, `<mxCell>`).\n\
2. Use stable snake_case IDs (`[a-z][a-z0-9_-]{{0,63}}`). Never reuse existing IDs for new elements.\n\
3. Copy `target_page_id` and `base_topology_fingerprint` verbatim from the wire context.\n\
4. Respect AWS scopes: Global/Regional services belong outside VPC/Subnet unless connected via VPC Endpoint; VPC/Subnet resources belong inside valid parent containers.\n\
5. Prefer `catalog_ref` entries from `catalog_hints` when available.\n\
6. Keep patches minimal and surgical."
    );

    let heal_note = if input.heal_round > 1 {
        format!(
            "\n\nSELF-HEALING ROUND {}: Fix ONLY the structured `validation_errors` listed in the wire context and return a valid replacement `TopologyPatch` JSON.",
            input.heal_round
        )
    } else {
        String::new()
    };

    let user_prompt =
        format!("USER REQUEST:\n{clean_prompt}{heal_note}\n\nWIRE CONTEXT (JSON):\n{wire_json}");

    Ok((
        AiCompletionRequest {
            request_id: input.request_id.to_string(),
            model: input.model,
            system_prompt,
            user_prompt,
            max_output_tokens: input.max_output_tokens,
            temperature_tenths: 1,
            expect_json: true,
        },
        redaction,
    ))
}

/// Defangs prompt-injection directives inside untrusted node labels, notes, and metadata fields.
fn sanitize_wire_strings(val: &mut serde_json::Value) {
    match val {
        serde_json::Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if matches!(
                    k.as_str(),
                    "label" | "subtitle" | "description" | "text" | "notes"
                ) {
                    if let Some(s) = v.as_str() {
                        *v = serde_json::Value::String(sanitize_untrusted_context(s, 512));
                        continue;
                    }
                }
                sanitize_wire_strings(v);
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                sanitize_wire_strings(item);
            }
        }
        _ => {}
    }
}
