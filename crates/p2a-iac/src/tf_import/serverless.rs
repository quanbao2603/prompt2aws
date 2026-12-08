use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Edge, EdgeDirection, EdgeRelation, Node, NodeKind};
use p2a_security_core::Redactor;
use serde_json::{json, Map, Value};

use super::builder::ParsedTfResource;
use crate::mapping::{build_imported_node, ImportedNodeSpec};
use crate::IacWarning;

pub(super) fn is_companion_wiring_type(rtype: &str) -> bool {
    matches!(
        rtype,
        "aws_cloudwatch_event_target"
            | "aws_lambda_permission"
            | "aws_iam_role_policy_attachment"
            | "aws_iam_role_policy"
    )
}

pub(super) fn apply_companion_wiring(
    parsed_resources: &[ParsedTfResource],
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut Vec<Node>,
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    for res in parsed_resources {
        match res.rtype.as_str() {
            "aws_cloudwatch_event_target" => {
                apply_event_target(res, addr_to_id, nodes, edges, edge_seen, redactor);
            }
            "aws_lambda_permission" => {
                apply_lambda_permission(res, addr_to_id, nodes, edges, edge_seen, redactor);
            }
            "aws_iam_role_policy_attachment" | "aws_iam_role_policy" => {
                // Recognized IAM attachment/inline policy resource; edges already captured via ref scan.
            }
            _ => {}
        }
    }
}

fn apply_event_target(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut Vec<Node>,
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    let rule_ref = find_referenced_addr(&res.body, addr_to_id, "aws_cloudwatch_event_rule.");
    let target_ref =
        find_referenced_target_addr(&res.body, addr_to_id, "aws_cloudwatch_event_rule.");

    let mut target_entry = Map::new();
    if let Some(tid) = res.attrs.get("target_id") {
        target_entry.insert("target_id".to_string(), json!(tid.trim_matches('"')));
    }
    if let Some(arn) = res.attrs.get("arn") {
        let (safe_arn, _) = redactor.redact_text(arn.trim_matches('"'));
        target_entry.insert("arn".to_string(), json!(safe_arn));
    }
    if let Some(rp) = extract_nested_retry_policy(&res.body) {
        target_entry.insert("retry_policy".to_string(), rp);
    }
    if let Some(dlq) = extract_nested_dlq(&res.body, redactor) {
        target_entry.insert("dead_letter_config".to_string(), dlq);
    }

    if let Some((rule_addr, rule_id)) = rule_ref {
        if let Some(rule_node) = nodes.iter_mut().find(|n| n.id == rule_id) {
            let arr = rule_node
                .metadata
                .entry("targets".to_string())
                .or_insert_with(|| json!([]));
            if let Some(vec) = arr.as_array_mut() {
                vec.push(Value::Object(target_entry));
            }
        }
        if let Some((_, target_id)) = target_ref {
            if edge_seen.insert((rule_id.clone(), target_id.clone())) {
                edges.push(Edge {
                    id: format!("e_{rule_id}_{target_id}"),
                    from: rule_id,
                    to: target_id,
                    label: Some("EventBridge Target".to_string()),
                    description: None,
                    direction: EdgeDirection::OneWay,
                    relation: Some(EdgeRelation::EventTrigger),
                    style: None,
                    iac_dependency: Some(true),
                    simulation_action: None,
                });
            }
        }
        let _ = rule_addr;
    } else if let Some(stable_id) = addr_to_id.get(&res.addr).cloned() {
        let mut meta = BTreeMap::new();
        meta.insert("terraform_address".to_string(), json!(res.addr));
        meta.insert("terraform_type".to_string(), json!(res.rtype));
        meta.insert("target".to_string(), Value::Object(target_entry));
        nodes.push(build_imported_node(
            stable_id,
            ImportedNodeSpec {
                slug: "amazon-eventbridge",
                entry_id: "service:application-integration:amazon-eventbridge",
                category: "application-integration",
                kind: NodeKind::Resource,
            },
            &res.rname,
            &res.rtype,
            meta,
            None,
        ));
    }
}

fn apply_lambda_permission(
    res: &ParsedTfResource,
    addr_to_id: &BTreeMap<String, String>,
    nodes: &mut Vec<Node>,
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    redactor: &Redactor,
) {
    let fn_ref = find_referenced_addr(&res.body, addr_to_id, "aws_lambda_function.");
    let rule_ref = find_referenced_addr(&res.body, addr_to_id, "aws_cloudwatch_event_rule.");

    let mut perm = Map::new();
    for k in [
        "statement_id",
        "action",
        "principal",
        "function_name",
        "source_arn",
    ] {
        if let Some(v) = res.attrs.get(k) {
            let (safe, _) = redactor.redact_text(v.trim_matches('"'));
            perm.insert(k.to_string(), json!(safe));
        }
    }

    if let Some((_, fn_id)) = fn_ref {
        if let Some(fn_node) = nodes.iter_mut().find(|n| n.id == fn_id) {
            let arr = fn_node
                .metadata
                .entry("lambda_permissions".to_string())
                .or_insert_with(|| json!([]));
            if let Some(vec) = arr.as_array_mut() {
                vec.push(Value::Object(perm));
            }
        }
        if let Some((_, rule_id)) = rule_ref {
            if edge_seen.insert((rule_id.clone(), fn_id.clone())) {
                edges.push(Edge {
                    id: format!("e_{rule_id}_{fn_id}"),
                    from: rule_id,
                    to: fn_id,
                    label: Some("Invoke Permission".to_string()),
                    description: None,
                    direction: EdgeDirection::OneWay,
                    relation: Some(EdgeRelation::EventTrigger),
                    style: None,
                    iac_dependency: Some(true),
                    simulation_action: None,
                });
            }
        }
    } else if let Some(stable_id) = addr_to_id.get(&res.addr).cloned() {
        let mut meta = BTreeMap::new();
        meta.insert("terraform_address".to_string(), json!(res.addr));
        meta.insert("terraform_type".to_string(), json!(res.rtype));
        meta.insert("lambda_permission".to_string(), Value::Object(perm));
        nodes.push(build_imported_node(
            stable_id,
            ImportedNodeSpec {
                slug: "aws-lambda",
                entry_id: "service:compute:aws-lambda",
                category: "compute",
                kind: NodeKind::Resource,
            },
            &res.rname,
            &res.rtype,
            meta,
            None,
        ));
    }
}

pub(super) fn enrich_serverless_tf_metadata(
    res: &ParsedTfResource,
    metadata: &mut BTreeMap<String, Value>,
    warnings: &mut Vec<IacWarning>,
    redactor: &Redactor,
) {
    if res.rtype == "aws_ssm_parameter" {
        let is_secure = res
            .attrs
            .get("type")
            .is_some_and(|t| t.trim_matches('"').eq_ignore_ascii_case("SecureString"));
        if is_secure {
            if let Some(raw_val) = res.attrs.get("value") {
                let cleaned = raw_val.trim();
                let is_var_ref = cleaned.starts_with("var.") || cleaned.starts_with("local.");
                metadata.insert("value".to_string(), json!("[REDACTED_SSM_VALUE]"));
                if !is_var_ref {
                    warnings.push(IacWarning {
                        code: "IAC_TF_SSM_SECURESTRING_STATE_RISK".to_string(),
                        element_id: res.addr.clone(),
                        message: format!(
                            "Imported SecureString '{}' had a non-variable value; redacted from preview and flagged for state security",
                            res.addr
                        ),
                    });
                }
            }
        }
    }

    if res.rtype == "aws_cloudwatch_metric_alarm" {
        for num_key in ["period", "evaluation_periods", "threshold"] {
            if let Some(raw) = res.attrs.get(num_key) {
                if let Ok(n) = raw.trim().parse::<u64>() {
                    metadata.insert(num_key.to_string(), json!(n));
                } else if let Ok(f) = raw.trim().parse::<f64>() {
                    metadata.insert(num_key.to_string(), json!(f));
                }
            }
        }
        if let Some(dims) = extract_brace_kv_block(&res.body, "dimensions", redactor) {
            metadata.insert("dimensions".to_string(), dims);
        }
    }

    if res.rtype == "aws_cloudwatch_log_group" {
        if let Some(raw) = res.attrs.get("retention_in_days") {
            if let Ok(n) = raw.trim().parse::<u64>() {
                metadata.insert("retention_in_days".to_string(), json!(n));
            }
        }
    }
}

fn find_referenced_addr<'a>(
    body: &str,
    addr_to_id: &'a BTreeMap<String, String>,
    prefix: &str,
) -> Option<(&'a str, String)> {
    for (addr, id) in addr_to_id {
        if addr.starts_with(prefix) && body.contains(addr.as_str()) {
            return Some((addr.as_str(), id.clone()));
        }
    }
    None
}

fn find_referenced_target_addr<'a>(
    body: &str,
    addr_to_id: &'a BTreeMap<String, String>,
    exclude_prefix: &str,
) -> Option<(&'a str, String)> {
    for (addr, id) in addr_to_id {
        if !addr.starts_with(exclude_prefix) && body.contains(addr.as_str()) {
            return Some((addr.as_str(), id.clone()));
        }
    }
    None
}

fn extract_nested_retry_policy(body: &str) -> Option<Value> {
    let block = extract_named_block(body, "retry_policy")?;
    let mut map = Map::new();
    for line in block.lines() {
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            if let Ok(n) = v.trim().parse::<u64>() {
                map.insert(key.to_string(), json!(n));
            }
        }
    }
    if map.is_empty() {
        None
    } else {
        Some(Value::Object(map))
    }
}

fn extract_nested_dlq(body: &str, redactor: &Redactor) -> Option<Value> {
    let block = extract_named_block(body, "dead_letter_config")?;
    for line in block.lines() {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == "arn" {
                let (safe, _) = redactor.redact_text(v.trim().trim_matches('"'));
                return Some(json!({ "arn": safe }));
            }
        }
    }
    None
}

fn extract_brace_kv_block(body: &str, key: &str, redactor: &Redactor) -> Option<Value> {
    let pos = body.find(key)?;
    let rest = &body[pos + key.len()..];
    let eq_rest = rest.trim_start().strip_prefix('=')?;
    let start = eq_rest.find('{')?;
    let inner = &eq_rest[start + 1..];
    let end = inner.find('}')?;
    let mut map = Map::new();
    for line in inner[..end].lines() {
        if let Some((k, v)) = line.split_once('=') {
            let (safe, _) = redactor.redact_text(v.trim().trim_matches('"'));
            map.insert(k.trim().to_string(), json!(safe));
        }
    }
    if map.is_empty() {
        None
    } else {
        Some(Value::Object(map))
    }
}

fn extract_named_block<'a>(body: &'a str, block_name: &str) -> Option<&'a str> {
    let pos = body.find(block_name)?;
    let rest = &body[pos + block_name.len()..];
    let open = rest.find('{')?;
    let inner = &rest[open + 1..];
    let close = inner.find('}')?;
    Some(&inner[..close])
}
