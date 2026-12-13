//! Strictly zero-write MCP `completion/complete` handler bounded to `--workspace` (`M2-4`).

use std::collections::{BTreeMap, BTreeSet};

use p2a_application::{EffectiveMcpPolicy, SampleDocumentService};
use p2a_ports::ProposalQueryFilter;
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use crate::protocol::prompts::check_prompt_visibility;
use crate::protocol::resources::{resource_required_toolset, validate_resource_id};
use crate::protocol::rpc_framing::unix_now_secs;
use crate::protocol::McpExecutionContext;

const MAX_COMPLETION_ITEMS: usize = 50;
const STATIC_THEMES: &[&str] = &["aws_official", "dark", "minimal_bw"];
const STATIC_EDGE_ROUTINGS: &[&str] = &["bezier", "orthogonal", "smooth_step", "straight"];
const STATIC_AWS_REGIONS: &[&str] = &[
    "ap-northeast-1",
    "ap-northeast-2",
    "ap-south-1",
    "ap-southeast-1",
    "ap-southeast-2",
    "ca-central-1",
    "eu-central-1",
    "eu-west-1",
    "eu-west-2",
    "sa-east-1",
    "us-east-1",
    "us-east-2",
    "us-west-1",
    "us-west-2",
];

enum CompletionTarget {
    Prompt,
    Resource { base_uri: String },
}

impl McpExecutionContext {
    pub(crate) fn handle_completion_complete(
        &self,
        params: &Value,
        policy: &EffectiveMcpPolicy,
    ) -> Result<Value, (i32, String)> {
        let target = parse_completion_ref(params, policy)?;
        let (arg_name, arg_value) = parse_completion_argument(params)?;
        let ctx_args = parse_completion_context(params)?;

        let candidates = self.collect_completion_candidates(target, &arg_name, &ctx_args)?;
        let prefix = arg_value.to_ascii_lowercase();
        let redactor = Redactor::new();

        let mut matching = Vec::new();
        let mut seen = BTreeSet::new();
        for raw in candidates {
            if !raw.to_ascii_lowercase().starts_with(&prefix) {
                continue;
            }
            let (safe, _) = redactor.redact_text(&raw);
            if seen.insert(safe.clone()) {
                matching.push(safe);
            }
        }

        let total = matching.len();
        let has_more = total > MAX_COMPLETION_ITEMS;
        matching.truncate(MAX_COMPLETION_ITEMS);

        Ok(json!({
            "completion": {
                "values": matching,
                "total": total,
                "hasMore": has_more
            }
        }))
    }

    fn collect_completion_candidates(
        &self,
        target: CompletionTarget,
        arg_name: &str,
        ctx_args: &BTreeMap<String, String>,
    ) -> Result<Vec<String>, (i32, String)> {
        match arg_name {
            "document_id" | "id" => {
                if matches!(target, CompletionTarget::Resource { ref base_uri } if base_uri.starts_with("p2a://proposals/"))
                {
                    let filter = ProposalQueryFilter {
                        include_terminal: true,
                        limit: 200,
                        ..Default::default()
                    };
                    let (items, _) = self
                        .shared
                        .services
                        .list_proposals_paged(&filter, unix_now_secs())
                        .map_err(|e| (-32000, e.to_string()))?;
                    let mut ids: Vec<String> = items.into_iter().map(|s| s.proposal_id).collect();
                    ids.sort();
                    Ok(ids)
                } else {
                    let mut docs = self
                        .shared
                        .services
                        .workspace()
                        .list_documents()
                        .map_err(|e| (-32000, e.to_string()))?;
                    docs.sort_by(|a, b| a.id.cmp(&b.id));
                    Ok(docs.into_iter().map(|d| d.id).collect())
                }
            }
            "page_id" => {
                let Some(doc_id) = resolve_context_document_id(&target, ctx_args)? else {
                    return Ok(Vec::new());
                };
                let Some(doc) = self
                    .shared
                    .services
                    .workspace()
                    .open_document(&doc_id)
                    .map_err(|e| (-32000, e.to_string()))?
                else {
                    return Ok(Vec::new());
                };
                Ok(doc.pages.into_iter().map(|p| p.id).collect())
            }
            "sample_id" => Ok(SampleDocumentService::list_sample_keys()
                .iter()
                .map(|s| (*s).to_string())
                .collect()),
            "source_rel_path" => {
                let files = self
                    .shared
                    .services
                    .list_workspace_iac_files()
                    .map_err(|e| (-32000, e.to_string()))?;
                Ok(files.into_iter().map(|f| f.rel_path).collect())
            }
            "theme" => Ok(STATIC_THEMES.iter().map(|s| (*s).to_string()).collect()),
            "edge_routing" => Ok(STATIC_EDGE_ROUTINGS
                .iter()
                .map(|s| (*s).to_string())
                .collect()),
            "region" => Ok(STATIC_AWS_REGIONS
                .iter()
                .map(|s| (*s).to_string())
                .collect()),
            _ => Ok(Vec::new()),
        }
    }
}

fn parse_completion_ref(
    params: &Value,
    policy: &EffectiveMcpPolicy,
) -> Result<CompletionTarget, (i32, String)> {
    let ref_obj = params
        .get("ref")
        .and_then(Value::as_object)
        .ok_or_else(|| (-32602, "missing completion 'ref' object".to_string()))?;
    let ref_type = ref_obj
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| (-32602, "missing completion ref.type".to_string()))?;

    match ref_type {
        "ref/prompt" => {
            let raw_name = ref_obj
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "missing ref.name for ref/prompt".to_string()))?;
            let name = validate_clean_token(raw_name, "ref.name", 128)?;
            check_prompt_visibility(name, policy)?;
            Ok(CompletionTarget::Prompt)
        }
        "ref/resource" => {
            let raw_uri = ref_obj
                .get("uri")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "missing ref.uri for ref/resource".to_string()))?;
            let uri = validate_clean_token(raw_uri, "ref.uri", 512)?;
            let base_uri = uri.split_once('?').map_or(uri, |(b, _)| b);
            let req_ts = resource_required_toolset(base_uri)
                .ok_or_else(|| (-32602, format!("unknown resource URI '{uri}'")))?;
            let is_samples = base_uri == "p2a://samples";
            let allowed = if is_samples {
                policy.allowed_toolsets.contains("core")
                    || policy.allowed_toolsets.contains("workbench")
            } else {
                policy.allowed_toolsets.contains(req_ts.as_str())
            };
            if !allowed {
                return Err((
                    -32601,
                    format!("MCP resource '{base_uri}' is disabled by --toolsets / policy"),
                ));
            }
            Ok(CompletionTarget::Resource {
                base_uri: base_uri.to_string(),
            })
        }
        other => Err((
            -32602,
            format!("invalid completion ref.type '{other}'; expected ref/prompt or ref/resource"),
        )),
    }
}

fn parse_completion_argument(params: &Value) -> Result<(String, String), (i32, String)> {
    let arg_obj = params
        .get("argument")
        .and_then(Value::as_object)
        .ok_or_else(|| (-32602, "missing completion 'argument' object".to_string()))?;
    let raw_name = arg_obj
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| (-32602, "missing completion argument.name".to_string()))?;
    let name = validate_clean_token(raw_name, "argument.name", 64)?.to_string();

    let raw_value = arg_obj
        .get("value")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            (
                -32602,
                "completion argument.value must be a string".to_string(),
            )
        })?;
    if raw_value.len() > 256 || raw_value.chars().any(char::is_control) {
        return Err((
            -32602,
            "invalid completion argument.value: too long or contains control characters"
                .to_string(),
        ));
    }
    Ok((name, raw_value.to_string()))
}

fn parse_completion_context(params: &Value) -> Result<BTreeMap<String, String>, (i32, String)> {
    let mut out = BTreeMap::new();
    let Some(ctx_val) = params.get("context") else {
        return Ok(out);
    };
    if ctx_val.is_null() {
        return Ok(out);
    }
    let Some(ctx_obj) = ctx_val.as_object() else {
        return Err((
            -32602,
            "invalid completion 'context': expected object".to_string(),
        ));
    };
    for key in ctx_obj.keys() {
        if key != "arguments" {
            return Err((
                -32602,
                format!("unsupported completion context field '{key}'; expected only 'arguments'"),
            ));
        }
    }
    if let Some(args_val) = ctx_obj.get("arguments") {
        let Some(args_obj) = args_val.as_object() else {
            return Err((
                -32602,
                "invalid completion context.arguments: expected string map object".to_string(),
            ));
        };
        for (k, v) in args_obj {
            if k.chars().any(char::is_control) {
                return Err((
                    -32602,
                    "invalid completion context argument key".to_string(),
                ));
            }
            let Some(s) = v.as_str() else {
                return Err((
                    -32602,
                    format!("invalid completion context.arguments['{k}']: expected string"),
                ));
            };
            if s.len() > 256 || s.chars().any(char::is_control) {
                return Err((
                    -32602,
                    format!(
                        "invalid completion context.arguments['{k}']: control chars or oversized"
                    ),
                ));
            }
            out.insert(k.clone(), s.to_string());
        }
    }
    Ok(out)
}

fn resolve_context_document_id(
    target: &CompletionTarget,
    ctx_args: &BTreeMap<String, String>,
) -> Result<Option<String>, (i32, String)> {
    if let Some(raw) = ctx_args.get("document_id").or_else(|| ctx_args.get("id")) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        return validate_resource_id(trimmed).map(|s| Some(s.to_string()));
    }
    if let CompletionTarget::Resource { base_uri } = target {
        if let Some(rest) = base_uri.strip_prefix("p2a://documents/") {
            if let Some((raw_id, _suffix)) = rest.rsplit_once('/') {
                if raw_id != "{id}" {
                    return validate_resource_id(raw_id).map(|s| Some(s.to_string()));
                }
            }
        }
    }
    Ok(None)
}

fn validate_clean_token<'a>(
    raw: &'a str,
    field: &str,
    max_len: usize,
) -> Result<&'a str, (i32, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > max_len || trimmed.chars().any(char::is_control) {
        return Err((
            -32602,
            format!("invalid completion '{field}': empty, oversized, or contains control chars"),
        ));
    }
    Ok(trimmed)
}
