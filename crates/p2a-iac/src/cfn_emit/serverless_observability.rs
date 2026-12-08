use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{ArchitecturePage, Node};
use serde_json::{json, Map, Value};

use super::resources::wrap_cfn_resource;
use super::serverless_events::build_event_rule;
use crate::hygiene::redact_untrusted_text;
use crate::mapping::resolve_ssm_param_type;
use crate::types::IacWarning;

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_cfn_serverless_resource(
    page: &ArchitecturePage,
    node: &Node,
    lid: &str,
    cfn_type: &str,
    node_tf_type: &BTreeMap<String, String>,
    elem_to_logical: &BTreeMap<String, String>,
    deps: Option<&BTreeSet<String>>,
    params: &mut Map<String, Value>,
    warnings: &mut Vec<IacWarning>,
) -> Option<Value> {
    match cfn_type {
        "AWS::Events::Rule" => Some(build_event_rule(
            page,
            node,
            lid,
            elem_to_logical,
            deps,
            warnings,
        )),
        "AWS::CloudWatch::Alarm" => Some(build_metric_alarm(
            page,
            node,
            node_tf_type,
            elem_to_logical,
            deps,
            warnings,
        )),
        "AWS::Logs::LogGroup" => Some(build_log_group(node, lid, deps, warnings)),
        "AWS::SSM::Parameter" => Some(build_ssm_parameter(node, lid, deps, params)),
        _ => None,
    }
}

fn build_metric_alarm(
    page: &ArchitecturePage,
    node: &Node,
    node_tf_type: &BTreeMap<String, String>,
    elem_to_logical: &BTreeMap<String, String>,
    deps: Option<&BTreeSet<String>>,
    warnings: &mut Vec<IacWarning>,
) -> Value {
    let mut props = Map::new();
    if let Some(name) = arg_str(node, &["alarm_name", "AlarmName"]) {
        props.insert("AlarmName".to_string(), json!(redact_untrusted_text(&name)));
    }
    let mut missing = Vec::new();
    for (tf_k, cfn_k) in [
        ("comparison_operator", "ComparisonOperator"),
        ("metric_name", "MetricName"),
        ("namespace", "Namespace"),
        ("statistic", "Statistic"),
    ] {
        if let Some(v) = arg_str(node, &[tf_k, cfn_k]) {
            props.insert(cfn_k.to_string(), json!(redact_untrusted_text(&v)));
        } else {
            missing.push(cfn_k);
        }
    }
    for (tf_k, cfn_k) in [
        ("evaluation_periods", "EvaluationPeriods"),
        ("period", "Period"),
        ("threshold", "Threshold"),
    ] {
        if let Some(v) = arg_val(node, &[tf_k, cfn_k]).filter(|v| v.is_number()) {
            props.insert(cfn_k.to_string(), v);
        } else {
            missing.push(cfn_k);
        }
    }
    if let Some(tmd) = arg_str(node, &["treat_missing_data", "TreatMissingData"]) {
        props.insert(
            "TreatMissingData".to_string(),
            json!(redact_untrusted_text(&tmd)),
        );
    }
    if let Some(desc) = arg_str(node, &["alarm_description", "AlarmDescription"]) {
        props.insert(
            "AlarmDescription".to_string(),
            json!(redact_untrusted_text(&desc)),
        );
    }

    if let Some(dims) = arg_val(node, &["dimensions", "Dimensions"]) {
        if dims.is_array() {
            props.insert("Dimensions".to_string(), dims);
        } else if let Some(obj) = dims.as_object() {
            let list: Vec<Value> = obj
                .iter()
                .map(|(k, v)| json!({ "Name": k, "Value": v }))
                .collect();
            props.insert("Dimensions".to_string(), Value::Array(list));
        }
    } else if let Some(fn_lid) = find_alarm_lambda_lid(page, node, node_tf_type, elem_to_logical) {
        props.insert(
            "Dimensions".to_string(),
            json!([{ "Name": "FunctionName", "Value": { "Ref": fn_lid } }]),
        );
    } else if let Some(fn_name) = arg_str(node, &["function_name", "FunctionName"]) {
        props.insert(
            "Dimensions".to_string(),
            json!([{ "Name": "FunctionName", "Value": redact_untrusted_text(&fn_name) }]),
        );
    }

    if !missing.is_empty() {
        warnings.push(IacWarning {
            code: "IAC_MISSING_ALARM_CONFIG".to_string(),
            element_id: node.id.clone(),
            message: format!(
                "CFN AWS::CloudWatch::Alarm '{}' omitted unprovided fields ({}) rather than fabricating numbers",
                node.id,
                missing.join(", ")
            ),
        });
    }
    wrap_cfn_resource("AWS::CloudWatch::Alarm", props, deps)
}

fn build_log_group(
    node: &Node,
    lid: &str,
    deps: Option<&BTreeSet<String>>,
    warnings: &mut Vec<IacWarning>,
) -> Value {
    let mut props = Map::new();
    let explicit_name = arg_str(node, &["name", "log_group_name", "LogGroupName"]).or_else(|| {
        node.subtitle
            .as_deref()
            .filter(|s| s.trim().starts_with('/'))
            .map(|s| s.trim().to_string())
    });
    if let Some(name) = explicit_name {
        props.insert(
            "LogGroupName".to_string(),
            json!(redact_untrusted_text(&name)),
        );
    } else {
        props.insert(
            "LogGroupName".to_string(),
            json!({ "Fn::Sub": format!("/prompt2aws/${{ProjectName}}/{lid}") }),
        );
    }
    if let Some(days) =
        arg_val(node, &["retention_in_days", "RetentionInDays"]).and_then(|v| v.as_u64())
    {
        props.insert("RetentionInDays".to_string(), json!(days));
    } else {
        warnings.push(IacWarning {
            code: "IAC_LOG_RETENTION_UNSPECIFIED".to_string(),
            element_id: node.id.clone(),
            message: format!(
                "CFN AWS::Logs::LogGroup '{}' has no RetentionInDays specified; omitted rather than shortening retention",
                node.id
            ),
        });
    }
    if let Some(kms) = arg_str(node, &["kms_key_id", "KmsKeyId"]) {
        props.insert("KmsKeyId".to_string(), json!(redact_untrusted_text(&kms)));
    }
    wrap_cfn_resource("AWS::Logs::LogGroup", props, deps)
}

fn build_ssm_parameter(
    node: &Node,
    lid: &str,
    deps: Option<&BTreeSet<String>>,
    params: &mut Map<String, Value>,
) -> Value {
    let ptype = resolve_ssm_param_type(node);
    let mut props = Map::new();
    if let Some(name) = arg_str(node, &["name", "parameter_name", "Name"]) {
        props.insert("Name".to_string(), json!(redact_untrusted_text(&name)));
    } else {
        props.insert(
            "Name".to_string(),
            json!({ "Fn::Sub": format!("/prompt2aws/${{ProjectName}}/{lid}") }),
        );
    }
    props.insert("Type".to_string(), json!(ptype.as_str()));
    let val_param = format!("{lid}Value");
    params.insert(
        val_param.clone(),
        json!({
            "Type": "String",
            "NoEcho": true,
            "Description": format!("Value for SSM Parameter {lid}")
        }),
    );
    props.insert("Value".to_string(), json!({ "Ref": val_param }));
    wrap_cfn_resource("AWS::SSM::Parameter", props, deps)
}

fn find_alarm_lambda_lid(
    page: &ArchitecturePage,
    alarm_node: &Node,
    node_tf_type: &BTreeMap<String, String>,
    elem_to_logical: &BTreeMap<String, String>,
) -> Option<String> {
    let mut direct_logs = Vec::new();
    for e in &page.topology.edges {
        let peer = if e.from == alarm_node.id {
            &e.to
        } else if e.to == alarm_node.id {
            &e.from
        } else {
            continue;
        };
        if node_tf_type.get(peer).map(String::as_str) == Some("aws_lambda_function") {
            return elem_to_logical.get(peer).cloned();
        }
        if node_tf_type.get(peer).map(String::as_str) == Some("aws_cloudwatch_log_group") {
            direct_logs.push(peer.as_str());
        }
    }
    for log_id in direct_logs {
        for e in &page.topology.edges {
            let peer = if e.from == log_id {
                &e.to
            } else if e.to == log_id {
                &e.from
            } else {
                continue;
            };
            if node_tf_type.get(peer).map(String::as_str) == Some("aws_lambda_function") {
                return elem_to_logical.get(peer).cloned();
            }
        }
    }
    None
}

pub(super) fn arg_val(node: &Node, keys: &[&str]) -> Option<Value> {
    for k in keys {
        if let Some(v) = node.iac.as_ref().and_then(|s| s.custom_args.get(*k)) {
            return Some(v.clone());
        }
        if let Some(v) = node.metadata.get(*k) {
            return Some(v.clone());
        }
    }
    None
}

pub(super) fn arg_str(node: &Node, keys: &[&str]) -> Option<String> {
    arg_val(node, keys)
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|s| !s.trim().is_empty())
}
