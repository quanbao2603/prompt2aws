use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{ArchitecturePage, Node};
use serde_json::{json, Map, Value};

use super::context::wrap_cfn_resource;
use super::serverless_events::build_event_rule;
use crate::checks::redact_untrusted_text;
use crate::descriptors::{by_cfn_type, descriptor, AwsResourceKey, CfnResourceTemplate};
use crate::mapping::resolve_ssm_param_type;
use crate::model_helpers::{find_alarm_lambda_ref, node_str_arg_raw, node_val_arg, PeerLookup};
use crate::types::IacWarning;

pub(super) struct CfnServerlessCtx<'a> {
    pub(super) page: &'a ArchitecturePage,
    pub(super) node_tf_type: &'a BTreeMap<String, String>,
    pub(super) elem_to_logical: &'a BTreeMap<String, String>,
    pub(super) params: &'a mut Map<String, Value>,
    pub(super) warnings: &'a mut Vec<IacWarning>,
}

pub(super) fn emit_cfn_serverless_resource(
    ctx: &mut CfnServerlessCtx<'_>,
    node: &Node,
    lid: &str,
    cfn_type: &str,
    deps: Option<&BTreeSet<String>>,
) -> Option<Value> {
    match by_cfn_type(cfn_type).map(|d| d.default_resource_props.cfn) {
        Some(CfnResourceTemplate::EventRule) => Some(build_event_rule(
            ctx.page,
            node,
            lid,
            ctx.elem_to_logical,
            deps,
            ctx.warnings,
        )),
        Some(CfnResourceTemplate::MetricAlarm) => Some(build_metric_alarm(
            ctx.page,
            node,
            ctx.node_tf_type,
            ctx.elem_to_logical,
            deps,
            ctx.warnings,
        )),
        Some(CfnResourceTemplate::LogGroup) => Some(build_log_group(node, lid, deps, ctx.warnings)),
        Some(CfnResourceTemplate::SsmParameter) => {
            Some(build_ssm_parameter(node, lid, deps, ctx.params))
        }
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
    if let Some(name) = node_str_arg_raw(node, &["alarm_name", "AlarmName"]) {
        props.insert("AlarmName".to_string(), json!(redact_untrusted_text(&name)));
    }
    let mut missing = Vec::new();
    for (tf_k, cfn_k) in [
        ("comparison_operator", "ComparisonOperator"),
        ("metric_name", "MetricName"),
        ("namespace", "Namespace"),
        ("statistic", "Statistic"),
    ] {
        if let Some(v) = node_str_arg_raw(node, &[tf_k, cfn_k]) {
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
        if let Some(v) = node_val_arg(node, &[tf_k, cfn_k]).filter(|v| v.is_number()) {
            props.insert(cfn_k.to_string(), v);
        } else {
            missing.push(cfn_k);
        }
    }
    if let Some(tmd) = node_str_arg_raw(node, &["treat_missing_data", "TreatMissingData"]) {
        props.insert(
            "TreatMissingData".to_string(),
            json!(redact_untrusted_text(&tmd)),
        );
    }
    if let Some(desc) = node_str_arg_raw(node, &["alarm_description", "AlarmDescription"]) {
        props.insert(
            "AlarmDescription".to_string(),
            json!(redact_untrusted_text(&desc)),
        );
    }

    let lookup = PeerLookup {
        page,
        node_tf_type,
        ref_by_id: elem_to_logical,
    };
    if let Some(dims) = node_val_arg(node, &["dimensions", "Dimensions"]) {
        if dims.is_array() {
            props.insert("Dimensions".to_string(), dims);
        } else if let Some(obj) = dims.as_object() {
            let list: Vec<Value> = obj
                .iter()
                .map(|(k, v)| json!({ "Name": k, "Value": v }))
                .collect();
            props.insert("Dimensions".to_string(), Value::Array(list));
        }
    } else if let Some(fn_lid) = find_alarm_lambda_ref(
        &lookup,
        node,
        descriptor(AwsResourceKey::LambdaFunction).tf_type,
        descriptor(AwsResourceKey::LogGroup).tf_type,
    ) {
        props.insert(
            "Dimensions".to_string(),
            json!([{ "Name": "FunctionName", "Value": { "Ref": fn_lid } }]),
        );
    } else if let Some(fn_name) = node_str_arg_raw(node, &["function_name", "FunctionName"]) {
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
    wrap_cfn_resource(
        descriptor(AwsResourceKey::MetricAlarm)
            .cfn_type
            .unwrap_or_default(),
        props,
        deps,
    )
}

fn build_log_group(
    node: &Node,
    lid: &str,
    deps: Option<&BTreeSet<String>>,
    warnings: &mut Vec<IacWarning>,
) -> Value {
    let mut props = Map::new();
    let explicit_name = node_str_arg_raw(node, &["name", "log_group_name", "LogGroupName"])
        .or_else(|| {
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
        node_val_arg(node, &["retention_in_days", "RetentionInDays"]).and_then(|v| v.as_u64())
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
    if let Some(kms) = node_str_arg_raw(node, &["kms_key_id", "KmsKeyId"]) {
        props.insert("KmsKeyId".to_string(), json!(redact_untrusted_text(&kms)));
    }
    wrap_cfn_resource(
        descriptor(AwsResourceKey::LogGroup)
            .cfn_type
            .unwrap_or_default(),
        props,
        deps,
    )
}

fn build_ssm_parameter(
    node: &Node,
    lid: &str,
    deps: Option<&BTreeSet<String>>,
    params: &mut Map<String, Value>,
) -> Value {
    let ptype = resolve_ssm_param_type(node);
    let mut props = Map::new();
    if let Some(name) = node_str_arg_raw(node, &["name", "parameter_name", "Name"]) {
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
    wrap_cfn_resource(
        descriptor(AwsResourceKey::SsmParameter)
            .cfn_type
            .unwrap_or_default(),
        props,
        deps,
    )
}
