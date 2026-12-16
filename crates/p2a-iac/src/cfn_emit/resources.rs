use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::Node;
use serde_json::{json, Map, Value};

use super::cfn_logical_id;
use super::edge::CfnExtraCtx;
use crate::descriptors::{
    by_cfn_type, by_tf_type, AwsResourceKey, CfnResourceTemplate, CfnStaticProp,
};
use crate::hygiene::redact_untrusted_text;
use crate::mapping::{resolve_ssm_param_type, SsmParamType};
use crate::security_emit::resolve_bedrock_grant;
use crate::types::IacWarning;

pub(super) fn build_node_resource(
    node: &Node,
    cfn_type: &str,
    subnet_lid: Option<&str>,
    vpc_lid: Option<&str>,
    deps: Option<&BTreeSet<String>>,
) -> Value {
    let mut props = Map::new();
    if let Some(s) = subnet_lid {
        props.insert("SubnetId".to_string(), json!({ "Ref": s }));
    } else if let Some(v) = vpc_lid {
        props.insert("VpcId".to_string(), json!({ "Ref": v }));
    }
    let template = by_cfn_type(cfn_type)
        .map(|d| d.default_resource_props.cfn)
        .unwrap_or(CfnResourceTemplate::DefaultNamed);
    match template {
        CfnResourceTemplate::StaticProps(pairs) => {
            for (k, v) in pairs {
                let val = match v {
                    CfnStaticProp::Bool(b) => json!(b),
                    CfnStaticProp::Int(n) => json!(n),
                    CfnStaticProp::Str(s) => json!(s),
                    CfnStaticProp::Json(raw) => {
                        serde_json::from_str::<Value>(raw).unwrap_or(Value::Null)
                    }
                };
                props.insert((*k).to_string(), val);
            }
        }
        _ => {
            props.insert(
                "Name".to_string(),
                json!(redact_untrusted_text(&node.label)),
            );
        }
    }
    wrap_cfn_resource(cfn_type, props, deps)
}

pub(super) fn wrap_cfn_resource(
    cfn_type: &str,
    props: Map<String, Value>,
    deps: Option<&BTreeSet<String>>,
) -> Value {
    let mut obj = Map::new();
    obj.insert("Type".to_string(), Value::String(cfn_type.to_string()));
    if let Some(d) = deps.filter(|s| !s.is_empty()) {
        obj.insert(
            "DependsOn".to_string(),
            Value::Array(d.iter().cloned().map(Value::String).collect()),
        );
    }
    obj.insert("Properties".to_string(), Value::Object(props));
    Value::Object(obj)
}

pub(super) fn emit_cfn_security_starters(
    ctx: &mut CfnExtraCtx<'_>,
    bedrock_targets: &BTreeSet<String>,
) {
    let nodes_by_id: BTreeMap<&str, &Node> = ctx
        .page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();

    let event_rule_tf = AwsResourceKey::EventRule.tf_type();
    let lambda_tf = AwsResourceKey::LambdaFunction.tf_type();
    let lambda_perm_cfn = AwsResourceKey::LambdaPermission
        .cfn_type()
        .unwrap_or_default();
    let iam_policy_cfn = AwsResourceKey::IamPolicy.cfn_type().unwrap_or_default();
    let ssm_tf = AwsResourceKey::SsmParameter.tf_type();

    for edge in &ctx.page.topology.edges {
        let (Some(&from_node), Some(&to_node)) = (
            nodes_by_id.get(edge.from.as_str()),
            nodes_by_id.get(edge.to.as_str()),
        ) else {
            continue;
        };
        let from_tf = ctx.node_tf_type.get(&edge.from).map(String::as_str);
        let to_tf = ctx.node_tf_type.get(&edge.to).map(String::as_str);

        if from_tf == Some(event_rule_tf) && to_tf == Some(lambda_tf) {
            let Some(lambda_lid) = ctx.elem_to_logical.get(&edge.to) else {
                continue;
            };
            let perm_lid = cfn_logical_id(
                "LambdaPerm",
                &format!("{}_{}", edge.from, edge.to),
                ctx.used_ids,
            );
            let mut props = Map::new();
            props.insert("Action".to_string(), json!("lambda:InvokeFunction"));
            props.insert(
                "FunctionName".to_string(),
                json!({ "Fn::GetAtt": [lambda_lid, "Arn"] }),
            );
            props.insert("Principal".to_string(), json!("events.amazonaws.com"));
            if let Some(rule_lid) = ctx.elem_to_logical.get(&edge.from) {
                props.insert(
                    "SourceArn".to_string(),
                    json!({ "Fn::GetAtt": [rule_lid, "Arn"] }),
                );
            } else {
                ctx.warnings.push(IacWarning {
                    code: "IAC_IAM_EVIDENCE_INCOMPLETE".to_string(),
                    element_id: to_node.id.clone(),
                    message: format!(
                        "CFN AWS::Lambda::Permission '{}' omitted SourceArn because rule '{}' is unmapped",
                        perm_lid, from_node.id
                    ),
                });
            }
            ctx.resources.insert(
                perm_lid.clone(),
                json!({ "Type": lambda_perm_cfn, "Properties": props }),
            );
            ctx.mapped_resources
                .push(format!("{lambda_perm_cfn}.{perm_lid}"));
            continue;
        }

        if from_tf == Some(lambda_tf) && bedrock_targets.contains(&to_node.id) {
            if let Some(spec) = resolve_bedrock_grant(edge, to_node, None, ctx.warnings) {
                let pol_lid = cfn_logical_id(
                    "Policy",
                    &format!("{}_{}", edge.from, edge.to),
                    ctx.used_ids,
                );
                let resource_val = if spec.resources.len() == 1 {
                    Value::String(spec.resources[0].clone())
                } else {
                    Value::Array(spec.resources.into_iter().map(Value::String).collect())
                };
                ctx.resources.insert(
                    pol_lid.clone(),
                    json!({
                        "Type": iam_policy_cfn,
                        "Properties": {
                            "PolicyName": pol_lid,
                            "PolicyDocument": {
                                "Version": "2012-10-17",
                                "Statement": [{
                                    "Effect": "Allow",
                                    "Action": spec.actions,
                                    "Resource": resource_val
                                }]
                            }
                        }
                    }),
                );
                ctx.mapped_resources
                    .push(format!("{iam_policy_cfn}.{pol_lid}"));
            }
            continue;
        }

        let (Some(ft), Some(tt)) = (from_tf, to_tf) else {
            continue;
        };
        if !by_tf_type(ft)
            .and_then(|d| d.iam_default_actions)
            .is_some_and(|i| i.cfn_cdk_caller)
        {
            continue;
        }
        let Some(target_iam) = by_tf_type(tt)
            .and_then(|d| d.iam_default_actions)
            .filter(|i| i.cfn_starter_enabled)
        else {
            continue;
        };
        let resource_expr = match ctx.elem_to_logical.get(&edge.to) {
            Some(dst_lid) if tt == ssm_tf => {
                json!({ "Fn::Sub": ["arn:${AWS::Partition}:ssm:${AWS::Region}:${AWS::AccountId}:parameter${Name}", { "Name": { "Ref": dst_lid } }] })
            }
            Some(dst_lid) => json!({ "Fn::GetAtt": [dst_lid, "Arn"] }),
            None if tt == ssm_tf
                && resolve_ssm_param_type(to_node) == SsmParamType::SecureString =>
            {
                json!("<attach-ssm-securestring-parameter-arn>")
            }
            None => continue,
        };
        let actions = Value::Array(
            target_iam
                .starter_actions
                .iter()
                .map(|a| Value::String((*a).to_string()))
                .collect(),
        );
        let pol_lid = cfn_logical_id(
            "Policy",
            &format!("{}_{}", edge.from, edge.to),
            ctx.used_ids,
        );
        let mut pol_obj = Map::new();
        pol_obj.insert("Type".to_string(), json!(iam_policy_cfn));
        if let Some(dst_lid) = ctx.elem_to_logical.get(&edge.to) {
            pol_obj.insert("DependsOn".to_string(), json!(dst_lid));
        }
        pol_obj.insert(
            "Properties".to_string(),
            json!({
                "PolicyName": pol_lid,
                "PolicyDocument": {
                    "Version": "2012-10-17",
                    "Statement": [{ "Effect": "Allow", "Action": actions, "Resource": resource_expr }]
                }
            }),
        );
        ctx.resources
            .insert(pol_lid.clone(), Value::Object(pol_obj));
        ctx.mapped_resources
            .push(format!("{iam_policy_cfn}.{pol_lid}"));
    }
}
