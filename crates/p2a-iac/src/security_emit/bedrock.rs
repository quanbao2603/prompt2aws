use p2a_schema::{Edge, Node};
use serde_json::Value;

use crate::hygiene::redact_untrusted_text;
use crate::types::IacWarning;

/// Resolved Bedrock IAM actions and target resource ARNs derived strictly from topology/edge evidence.
pub(crate) struct BedrockGrantSpec {
    pub(crate) actions: Vec<String>,
    pub(crate) resources: Vec<String>,
}

pub(crate) fn resolve_bedrock_grant(
    edge: &Edge,
    target_node: &Node,
    mapped_tf_addr: Option<&str>,
    warnings: &mut Vec<IacWarning>,
) -> Option<BedrockGrantSpec> {
    let actions = resolve_bedrock_actions(edge, target_node);
    if actions.is_empty() {
        warnings.push(IacWarning {
            code: "IAC_IAM_EVIDENCE_INCOMPLETE".to_string(),
            element_id: target_node.id.clone(),
            message: format!(
                "Bedrock edge '{}' -> '{}' lacks API operation evidence (Converse/InvokeModel/streaming); IAM actions not guessed",
                edge.from, target_node.id
            ),
        });
        return None;
    }

    let resources = resolve_bedrock_resources(edge, target_node, mapped_tf_addr, warnings);
    Some(BedrockGrantSpec { actions, resources })
}

fn resolve_bedrock_actions(edge: &Edge, target_node: &Node) -> Vec<String> {
    if let Some(explicit) = explicit_action_list(edge, target_node) {
        return explicit;
    }

    let hay = format!(
        "{} {} {} {} {}",
        edge.label
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase(),
        edge.description
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase(),
        target_node.label.to_ascii_lowercase(),
        target_node
            .subtitle
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase(),
        meta_str(target_node, &["operations", "bedrock_operation"])
            .unwrap_or_default()
            .to_ascii_lowercase()
    );

    let mut actions = Vec::new();
    let has_stream = hay.contains("conversestream")
        || hay.contains("converse_stream")
        || hay.contains("converse stream")
        || hay.contains("invokemodelwithresponsestream")
        || hay.contains("invoke_model_with_response_stream")
        || hay.contains("streaming");
    let has_invoke =
        hay.contains("converse") || hay.contains("invokemodel") || hay.contains("invoke_model");
    let has_guardrail = hay.contains("applyguardrail") || hay.contains("guardrail");

    if has_invoke {
        actions.push("bedrock:InvokeModel".to_string());
    }
    if has_stream {
        actions.push("bedrock:InvokeModelWithResponseStream".to_string());
    }
    if has_guardrail {
        actions.push("bedrock:ApplyGuardrail".to_string());
    }
    actions
}

fn explicit_action_list(edge: &Edge, target_node: &Node) -> Option<Vec<String>> {
    for key in ["bedrock_actions", "iam_actions"] {
        if let Some(val) = target_node
            .iac
            .as_ref()
            .and_then(|s| s.custom_args.get(key))
            .or_else(|| target_node.metadata.get(key))
        {
            let parsed = parse_string_list(val);
            if !parsed.is_empty() {
                return Some(parsed);
            }
        }
    }
    let _ = edge;
    None
}

fn resolve_bedrock_resources(
    edge: &Edge,
    target_node: &Node,
    mapped_tf_addr: Option<&str>,
    warnings: &mut Vec<IacWarning>,
) -> Vec<String> {
    if let Some(addr) = mapped_tf_addr {
        return vec![format!("{addr}.arn")];
    }

    let mut out = Vec::new();
    if let Some(arn) = target_node
        .aws_ref
        .as_ref()
        .and_then(|r| r.arn.as_deref())
        .filter(|a| !a.trim().is_empty())
    {
        out.push(redact_untrusted_text(arn));
    }
    for key in [
        "inference_profile_arn",
        "model_arn",
        "resource_arn",
        "resource_arns",
    ] {
        if let Some(val) = target_node
            .iac
            .as_ref()
            .and_then(|s| s.custom_args.get(key))
            .or_else(|| target_node.metadata.get(key))
        {
            for item in parse_string_list(val) {
                let safe = redact_untrusted_text(&item);
                if !out.contains(&safe) {
                    out.push(safe);
                }
            }
        }
    }

    if out.is_empty() {
        warnings.push(IacWarning {
            code: "IAC_IAM_EVIDENCE_INCOMPLETE".to_string(),
            element_id: target_node.id.clone(),
            message: format!(
                "Bedrock target '{}' (edge '{}') has no model or inference-profile ARN; emitted typed placeholder instead of guessing least-privilege ARN",
                target_node.id, edge.id
            ),
        });
        out.push("<attach-bedrock-model-or-inference-profile-arn>".to_string());
    }
    out
}

fn parse_string_list(val: &Value) -> Vec<String> {
    match val {
        Value::String(s) => s
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn meta_str<'a>(node: &'a Node, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(s) = node
            .iac
            .as_ref()
            .and_then(|slot| slot.custom_args.get(*k))
            .and_then(Value::as_str)
            .or_else(|| node.metadata.get(*k).and_then(Value::as_str))
        {
            return Some(s);
        }
    }
    None
}
