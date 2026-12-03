//! Structured prompt builder using `p2a_schema::build_ai_wire_request` + `Redactor`.

use std::collections::BTreeSet;

use p2a_ports::AiCompletionRequest;
use p2a_schema::{
    build_ai_wire_request, AiSelection, ArchitectureDocument, CatalogHint, ValidationIssue,
};
use p2a_security::{sanitize_untrusted_context, RedactionReport, Redactor};

use crate::error::{ai_error_codes, AiError};

pub const SYSTEM_PROMPT_VERSION: &str = "p2a-ai-prompt/2";

const MAX_CONTEXT_JSON_BYTES: usize = 256 * 1024;

/// Pages exceeding this node count automatically summarize non-selected topology regions
/// so large architectures remain within `max_context_bytes` (`T2.2`).
pub const LARGE_TOPOLOGY_NODE_THRESHOLD: usize = 100;

/// Compact, schema-valid 1-shot `TopologyPatch` v1 example guiding smaller models (7B/8B/flash).
pub const FEW_SHOT_TOPOLOGY_PATCH_EXAMPLE: &str = r#"{"patch_kind":"topology","patch_version":1,"target_page_id":"page_main","base_topology_fingerprint":"sha256:COPY_FROM_CONTEXT","summary":"Add S3 static bucket connected from CloudFront","source":{"actor":"ai","request_id":"req-1"},"operations":[{"op":"add_node","node":{"id":"static_assets_s3","kind":"service","label":"Static Assets Bucket","catalog_ref":{"catalog_id":"aws-official","entry_id":"service:storage:amazon-simple-storage-service","kind":"service","slug":"amazon-simple-storage-service"}}},{"op":"add_edge","edge":{"id":"edge_cf_to_s3","from":"cloudfront","to":"static_assets_s3","label":"Origin HTTPS","direction":"one_way"}}]}"#;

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
        input.selection.clone(),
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

    let system_prompt = format!(
        "You are prompt2aws semantic architecture assistant ({SYSTEM_PROMPT_VERSION}).\n\
Return ONLY a single valid JSON object conforming to `TopologyPatch` v1.\n\
HARD RULES:\n\
1. NEVER emit coordinates or layout fields (`x`, `y`, `w`, `h`, `width`, `height`, `waypoints`, `source_port`, `target_port`, `layout_overrides`, `raw_xml`, `<mxCell>`).\n\
2. Use stable snake_case IDs (`[a-z][a-z0-9_-]{{0,63}}`). Never reuse existing IDs for new elements.\n\
3. Copy `target_page_id` and `base_topology_fingerprint` verbatim from the wire context.\n\
4. Respect AWS scopes: Global/Regional services belong outside VPC/Subnet unless connected via VPC Endpoint; VPC/Subnet resources belong inside valid parent containers.\n\
5. Prefer `catalog_ref` entries from `catalog_hints` when available.\n\
6. Keep patches minimal and surgical.\n\
COMPACT EXAMPLE OUTPUT:\n\
{FEW_SHOT_TOPOLOGY_PATCH_EXAMPLE}"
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

/// Filters large pages (> 100 nodes) around `selection` + 1-hop neighbors & ancestor containers
/// so outbound wire context stays bounded without modifying `base_topology_fingerprint`.
fn summarize_large_topology_context(wire_val: &mut serde_json::Value, selection: &AiSelection) {
    let Some(root_obj) = wire_val.as_object_mut() else {
        return;
    };
    let Some(topo_obj) = root_obj.get_mut("topology").and_then(|v| v.as_object_mut()) else {
        return;
    };
    let total_nodes = topo_obj
        .get("nodes")
        .and_then(|v| v.as_array())
        .map_or(0, Vec::len);
    if total_nodes <= LARGE_TOPOLOGY_NODE_THRESHOLD {
        return;
    }

    let mut focus_nodes: BTreeSet<String> = selection.node_ids.iter().cloned().collect();
    let mut focus_containers: BTreeSet<String> = selection.container_ids.iter().cloned().collect();

    // If user selected containers, include direct child nodes in focus.
    if let Some(nodes) = topo_obj.get("nodes").and_then(|v| v.as_array()) {
        for n in nodes {
            let parent = n.get("parent").and_then(|v| v.as_str());
            let id = n.get("id").and_then(|v| v.as_str());
            if let (Some(p), Some(nid)) = (parent, id) {
                if focus_containers.contains(p) {
                    focus_nodes.insert(nid.to_string());
                }
            }
        }
        // Fallback if selection is empty: keep first 60 deterministic nodes.
        if focus_nodes.is_empty() {
            for n in nodes.iter().take(60) {
                if let Some(nid) = n.get("id").and_then(|v| v.as_str()) {
                    focus_nodes.insert(nid.to_string());
                }
            }
        }
    }

    // Expand by 1-hop neighbors connected via edges.
    if let Some(edges) = topo_obj.get("edges").and_then(|v| v.as_array()) {
        let seed_nodes = focus_nodes.clone();
        for e in edges {
            let from = e.get("from").and_then(|v| v.as_str());
            let to = e.get("to").and_then(|v| v.as_str());
            if let (Some(f), Some(t)) = (from, to) {
                if seed_nodes.contains(f) || seed_nodes.contains(t) {
                    focus_nodes.insert(f.to_string());
                    focus_nodes.insert(t.to_string());
                }
            }
        }
    }

    // Retain focused nodes & collect their parent containers.
    let mut omitted_nodes = 0usize;
    if let Some(nodes) = topo_obj.get_mut("nodes").and_then(|v| v.as_array_mut()) {
        let before = nodes.len();
        nodes.retain(|n| {
            let keep = n
                .get("id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| focus_nodes.contains(id));
            if keep {
                if let Some(parent) = n.get("parent").and_then(|v| v.as_str()) {
                    focus_containers.insert(parent.to_string());
                }
            }
            keep
        });
        omitted_nodes = before.saturating_sub(nodes.len());
    }

    // Retain edges touching focused nodes.
    if let Some(edges) = topo_obj.get_mut("edges").and_then(|v| v.as_array_mut()) {
        edges.retain(|e| {
            let f = e.get("from").and_then(|v| v.as_str()).unwrap_or_default();
            let t = e.get("to").and_then(|v| v.as_str()).unwrap_or_default();
            focus_nodes.contains(f) && focus_nodes.contains(t)
        });
    }

    // Pull in ancestor containers of focused containers.
    if let Some(containers) = topo_obj.get("containers").and_then(|v| v.as_array()) {
        for _ in 0..8 {
            let mut added = false;
            for c in containers {
                if let Some(cid) = c.get("id").and_then(|v| v.as_str()) {
                    if focus_containers.contains(cid) {
                        if let Some(p) = c.get("parent").and_then(|v| v.as_str()) {
                            if focus_containers.insert(p.to_string()) {
                                added = true;
                            }
                        }
                    }
                }
            }
            if !added {
                break;
            }
        }
    }

    if let Some(containers) = topo_obj
        .get_mut("containers")
        .and_then(|v| v.as_array_mut())
    {
        containers.retain(|c| {
            c.get("id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| focus_containers.contains(id))
        });
    }

    root_obj.insert(
        "context_summarization".to_string(),
        serde_json::json!({
            "summarized": true,
            "original_node_count": total_nodes,
            "retained_node_count": focus_nodes.len(),
            "omitted_node_count": omitted_nodes
        }),
    );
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
