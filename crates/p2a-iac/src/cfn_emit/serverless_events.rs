use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{ArchitecturePage, Node};
use serde_json::{json, Map, Value};

use super::resources::wrap_cfn_resource;
use super::serverless_observability::{arg_str, arg_val};
use crate::hygiene::redact_untrusted_text;
use crate::types::IacWarning;

pub(super) fn build_event_rule(
    page: &ArchitecturePage,
    node: &Node,
    lid: &str,
    elem_to_logical: &BTreeMap<String, String>,
    deps: Option<&BTreeSet<String>>,
    warnings: &mut Vec<IacWarning>,
) -> Value {
    let mut props = Map::new();
    if let Some(name) = arg_str(node, &["name", "Name", "rule_name"]) {
        props.insert("Name".to_string(), json!(redact_untrusted_text(&name)));
    }
    if let Some(desc) = arg_str(node, &["description", "Description"]) {
        props.insert(
            "Description".to_string(),
            json!(redact_untrusted_text(&desc)),
        );
    }
    if let Some(bus) = arg_str(node, &["event_bus_name", "EventBusName"]) {
        props.insert(
            "EventBusName".to_string(),
            json!(redact_untrusted_text(&bus)),
        );
    }
    let sched = arg_str(node, &["schedule_expression", "ScheduleExpression"]);
    if let Some(ref s) = sched {
        props.insert(
            "ScheduleExpression".to_string(),
            json!(redact_untrusted_text(s)),
        );
    }
    if let Some(pat) = arg_val(node, &["event_pattern", "EventPattern"]) {
        props.insert("EventPattern".to_string(), pat);
    } else if has_alarm_trigger_evidence(page, node) {
        props.insert(
            "EventPattern".to_string(),
            json!({
                "source": ["aws.cloudwatch"],
                "detail-type": ["CloudWatch Alarm State Change"],
                "detail": { "state": { "value": ["ALARM"] } }
            }),
        );
    } else if sched.is_none() {
        warnings.push(IacWarning {
            code: "IAC_INCOMPLETE_EVENT_RULE".to_string(),
            element_id: node.id.clone(),
            message: format!(
                "CFN AWS::Events::Rule '{}' has no explicit EventPattern or ScheduleExpression",
                node.id
            ),
        });
    }

    let mut targets = Vec::new();
    let meta_targets = node.metadata.get("targets").and_then(Value::as_array);
    for edge in &page.topology.edges {
        if edge.from != node.id {
            continue;
        }
        let Some(target_lid) = elem_to_logical.get(&edge.to) else {
            continue;
        };
        let matched = meta_targets.and_then(|arr| {
            arr.iter().find(|t| {
                t.get("id")
                    .or_else(|| t.get("Id"))
                    .or_else(|| t.get("target_id"))
                    .and_then(Value::as_str)
                    .is_some_and(|tid| tid == edge.to || tid == target_lid)
            })
        });
        let tid = matched
            .and_then(|t| {
                t.get("Id")
                    .or_else(|| t.get("target_id"))
                    .and_then(Value::as_str)
            })
            .unwrap_or(&edge.to);
        let mut target_obj = Map::new();
        target_obj.insert("Id".to_string(), json!(tid));
        target_obj.insert(
            "Arn".to_string(),
            json!({ "Fn::GetAtt": [target_lid, "Arn"] }),
        );
        attach_cfn_retry_and_dlq(&mut target_obj, node, matched);
        targets.push(Value::Object(target_obj));
    }
    if targets.is_empty() {
        if let Some(arr) = meta_targets {
            for item in arr {
                if item.get("Arn").is_some() || item.get("arn").is_some() {
                    targets.push(item.clone());
                }
            }
        }
    }
    if !targets.is_empty() {
        props.insert("Targets".to_string(), Value::Array(targets));
    }
    let _ = lid;
    wrap_cfn_resource("AWS::Events::Rule", props, deps)
}

fn attach_cfn_retry_and_dlq(
    target_obj: &mut Map<String, Value>,
    rule_node: &Node,
    matched: Option<&Value>,
) {
    let max_age = matched
        .and_then(|t| t.get("RetryPolicy").or_else(|| t.get("retry_policy")))
        .and_then(|rp| {
            rp.get("MaximumEventAgeInSeconds")
                .or_else(|| rp.get("maximum_event_age_in_seconds"))
        })
        .and_then(Value::as_u64)
        .or_else(|| arg_val(rule_node, &["maximum_event_age_in_seconds"]).and_then(|v| v.as_u64()));
    let max_retries = matched
        .and_then(|t| t.get("RetryPolicy").or_else(|| t.get("retry_policy")))
        .and_then(|rp| {
            rp.get("MaximumRetryAttempts")
                .or_else(|| rp.get("maximum_retry_attempts"))
        })
        .and_then(Value::as_u64)
        .or_else(|| arg_val(rule_node, &["maximum_retry_attempts"]).and_then(|v| v.as_u64()));
    if max_age.is_some() || max_retries.is_some() {
        let mut rp = Map::new();
        if let Some(age) = max_age {
            rp.insert("MaximumEventAgeInSeconds".to_string(), json!(age));
        }
        if let Some(ret) = max_retries {
            rp.insert("MaximumRetryAttempts".to_string(), json!(ret));
        }
        target_obj.insert("RetryPolicy".to_string(), Value::Object(rp));
    }
    let dlq = matched
        .and_then(|t| {
            t.get("DeadLetterConfig")
                .or_else(|| t.get("dead_letter_config"))
        })
        .and_then(|d| d.get("Arn").or_else(|| d.get("arn")))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| arg_str(rule_node, &["dlq_arn", "dead_letter_arn"]));
    if let Some(arn) = dlq {
        target_obj.insert(
            "DeadLetterConfig".to_string(),
            json!({ "Arn": redact_untrusted_text(&arn) }),
        );
    }
}

fn has_alarm_trigger_evidence(page: &ArchitecturePage, rule_node: &Node) -> bool {
    let text = format!(
        "{} {}",
        rule_node.label.to_ascii_lowercase(),
        rule_node
            .subtitle
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase()
    );
    if text.contains("alarm") {
        return true;
    }
    page.topology.edges.iter().any(|e| {
        e.to == rule_node.id
            && (e
                .label
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .contains("alarm")
                || e.description
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .contains("alarm"))
    })
}
