//! MCP `prompts/list` and `prompts/get` handlers for 5 advisory architecture workflows (`MCP-6`).
//!
//! Prompts are strictly instructional workflows that guide tool selection and enforce
//! the Human Approval Gate — they NEVER grant approval tokens or mutate workspace state.

use p2a_application::EffectiveMcpPolicy;
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use crate::protocol::budget::{
    decode_cursor, hash_filter_parts, insert_next_cursor, paginate_slice, DEFAULT_LIST_PAGE_SIZE,
    MAX_LIST_PAGE_SIZE,
};
use crate::tools::ToolToolset;

struct PromptSpec {
    name: &'static str,
    description: &'static str,
    toolset: ToolToolset,
    required_tool: &'static str,
    args: &'static [(&'static str, &'static str, bool)],
}

const MCP_PROMPTS: &[PromptSpec] = &[
    PromptSpec {
        name: "design_from_prd",
        description: "Turn a PRD or feature summary into a validated AWS architecture preview (advisory only; requires human approval before commit).",
        toolset: ToolToolset::Ai,
        required_tool: "p2a_generate_architecture_preview",
        args: &[
            ("prd_summary", "Short PRD or workload requirements summary", true),
            ("document_id", "Optional target document ID for pre-document draft", false),
        ],
    },
    PromptSpec {
        name: "well_architected_audit",
        description: "Run a read-only 6-pillar AWS Well-Architected & guardrails audit on an existing document.",
        toolset: ToolToolset::Eca,
        required_tool: "p2a_review_architecture",
        args: &[
            ("document_id", "Target document ID to audit", true),
            ("monthly_budget_usd", "Optional monthly USD budget threshold", false),
        ],
    },
    PromptSpec {
        name: "guardrail_remediation",
        description: "Review security/cost guardrail violations and preview deterministic 1-click Auto-Fix proposals for human approval.",
        toolset: ToolToolset::Eca,
        required_tool: "p2a_preview_finding_autofix",
        args: &[
            ("document_id", "Target document ID", true),
            ("finding_id", "Optional specific finding ID to remediate first", false),
        ],
    },
    PromptSpec {
        name: "iac_drift_triage",
        description: "Inspect workspace IaC files and triage bidirectional drift proposals without mutating files or auto-applying.",
        toolset: ToolToolset::Eca,
        required_tool: "p2a_compare_workspace_drift",
        args: &[
            ("document_id", "Target document ID", true),
            ("source_rel_path", "Optional workspace-relative Terraform/CFN path", false),
        ],
    },
    PromptSpec {
        name: "cost_review",
        description: "Run a read-only offline monthly cost estimation and What-If sensitivity check across document pages.",
        toolset: ToolToolset::Workbench,
        required_tool: "p2a_estimate_pricing",
        args: &[
            ("document_id", "Target document ID", true),
            ("page_id", "Optional page ID scope", false),
            ("region", "Optional AWS region code (e.g. us-east-1)", false),
        ],
    },
];

fn prompt_visible_under_policy(spec: &PromptSpec, policy: &EffectiveMcpPolicy) -> bool {
    policy.allowed_toolsets.contains(spec.toolset.as_str())
        && policy.is_tool_visible(spec.required_tool)
}

pub(crate) fn check_prompt_visibility(
    name: &str,
    policy: &EffectiveMcpPolicy,
) -> Result<(), (i32, String)> {
    let spec = MCP_PROMPTS
        .iter()
        .find(|p| p.name == name)
        .ok_or_else(|| (-32602, format!("unknown MCP prompt '{name}'")))?;
    if !prompt_visible_under_policy(spec, policy) {
        return Err((
            -32601,
            format!("MCP prompt '{name}' is disabled by active --profile / --toolsets / policy"),
        ));
    }
    Ok(())
}

pub(crate) fn handle_prompts_list(
    params: &Value,
    policy: &EffectiveMcpPolicy,
) -> Result<Value, (i32, String)> {
    let limit = match params.get("limit") {
        Some(v) => {
            let raw = v.as_u64().ok_or_else(|| {
                (
                    -32602,
                    "invalid 'limit': expected positive integer".to_string(),
                )
            })?;
            (raw as usize).clamp(1, MAX_LIST_PAGE_SIZE)
        }
        None => DEFAULT_LIST_PAGE_SIZE,
    };
    let prof_key: String = policy
        .allowed_profiles
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join(",");
    let ts_key: String = policy
        .allowed_toolsets
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join(",");
    let denied_key: String = policy
        .denied_tools
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join(",");
    let filter_hash = hash_filter_parts(&[
        "prompts/list",
        &prof_key,
        &ts_key,
        &denied_key,
        &limit.to_string(),
    ]);
    let offset = match params.get("cursor") {
        Some(v) => {
            let cursor_str = v
                .as_str()
                .ok_or_else(|| (-32602, "invalid 'cursor': expected string".to_string()))?;
            decode_cursor(cursor_str, "prompts/list", &filter_hash)?
        }
        None => 0,
    };

    let descriptors: Vec<Value> = MCP_PROMPTS
        .iter()
        .filter(|p| prompt_visible_under_policy(p, policy))
        .map(|p| {
            let arguments: Vec<Value> = p
                .args
                .iter()
                .map(|(n, d, req)| json!({ "name": n, "description": d, "required": req }))
                .collect();
            json!({
                "name": p.name,
                "description": p.description,
                "arguments": arguments
            })
        })
        .collect();

    let (page, next_cursor) =
        paginate_slice(&descriptors, offset, limit, "prompts/list", &filter_hash);
    let mut obj = serde_json::Map::new();
    obj.insert("prompts".to_string(), Value::Array(page));
    insert_next_cursor(&mut obj, next_cursor.as_deref());
    Ok(Value::Object(obj))
}

pub(crate) fn handle_prompts_get(
    params: &Value,
    policy: &EffectiveMcpPolicy,
) -> Result<Value, (i32, String)> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| (-32602, "missing prompt 'name'".to_string()))?;
    let spec = MCP_PROMPTS
        .iter()
        .find(|p| p.name == name)
        .ok_or_else(|| (-32602, format!("unknown MCP prompt '{name}'")))?;
    if !prompt_visible_under_policy(spec, policy) {
        return Err((
            -32601,
            format!("MCP prompt '{name}' is disabled by active --profile / --toolsets / policy"),
        ));
    }

    let args_obj = params
        .get("arguments")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    for (arg_name, _, required) in spec.args {
        if *required {
            let present = args_obj
                .get(*arg_name)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if !present {
                return Err((
                    -32602,
                    format!("missing required prompt argument '{arg_name}' for '{name}'"),
                ));
            }
        }
    }

    let arg = |k: &str| -> String {
        args_obj
            .get(k)
            .and_then(Value::as_str)
            .map(sanitize_untrusted_context)
            .unwrap_or_default()
    };

    let body = match name {
        "design_from_prd" => format!(
            "Advisory workflow (does NOT grant approval):\n\
            1. If the PRD is large (> 4,000 chars), first distill it with `p2a_distill_spec` into a concise Architecture Brief.\n\
            2. Search AWS catalog slugs with `p2a_search_catalog`.\n\
            3. Generate a preview with `p2a_generate_architecture_preview` (document_id='{}').\n\
            4. Present the `proposal_id` to the user for human approval in Local Web Canvas or CLI before calling `p2a_commit_proposal`.\n\
            <untrusted_context name=\"prd_summary\">{}</untrusted_context>",
            arg("document_id"),
            arg("prd_summary")
        ),
        "well_architected_audit" => format!(
            "Advisory workflow (read-only):\n\
            1. Inspect topology sections with `p2a_get_topology` (document_id='{}').\n\
            2. Run `p2a_review_architecture` (monthly_budget_usd='{}') and `p2a_evaluate_guardrails`.\n\
            3. Summarize 6-pillar findings strictly from tool outputs.",
            arg("document_id"),
            arg("monthly_budget_usd")
        ),
        "guardrail_remediation" => format!(
            "Advisory workflow (does NOT grant approval):\n\
            1. Run `p2a_evaluate_guardrails` on document '{}'.\n\
            2. Call `p2a_preview_finding_autofix` (finding_id='{}') to persist a pending proposal.\n\
            3. Ask the user to approve the resulting `proposal_id` in Web Canvas or CLI.",
            arg("document_id"),
            arg("finding_id")
        ),
        "iac_drift_triage" => format!(
            "Advisory workflow (does NOT grant approval):\n\
            1. List bounded IaC files via `p2a_list_workspace_iac_files`.\n\
            2. Run `p2a_compare_workspace_drift` (document_id='{}', source_rel_path='{}').\n\
            3. Preserve `stale_candidates` for human review; never auto-delete or auto-apply.",
            arg("document_id"),
            arg("source_rel_path")
        ),
        "cost_review" => format!(
            "Advisory workflow (read-only):\n\
            1. List pages via `p2a_list_pages` for document '{}'.\n\
            2. Run `p2a_estimate_pricing` (page_id='{}', region='{}') and summarize unpriced/unknown SKU items.",
            arg("document_id"),
            arg("page_id"),
            arg("region")
        ),
        _ => String::new(),
    };

    Ok(json!({
        "description": spec.description,
        "messages": [
            {
                "role": "user",
                "content": {
                    "type": "text",
                    "text": body
                }
            }
        ]
    }))
}

fn sanitize_untrusted_context(raw: &str) -> String {
    let (redacted, _) = Redactor::new().redact_text(raw.trim());
    redacted
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
