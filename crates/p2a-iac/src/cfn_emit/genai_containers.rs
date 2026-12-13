use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{ArchitecturePage, ContainerKind, EdgeRelation, Node};
use serde_json::{json, Map, Value};

use super::cfn_logical_id;
use super::edge::{build_cfn_apigw, build_cfn_cloudfront, build_cfn_waf, CfnExtraCtx};
use super::resources::wrap_cfn_resource;
use crate::hcl_emit::{
    is_placeholder_value, node_bool_arg, node_str_arg, node_str_list_arg, node_u64_arg,
    node_val_arg, resolve_subnet_az_key,
};
use crate::hygiene::redact_untrusted_text;
use crate::mapping::find_ancestor_vpc;
use crate::types::IacWarning;

pub(super) fn emit_cfn_edge_genai_container_node(
    ctx: &mut CfnExtraCtx<'_>,
    node: &Node,
    lid: &str,
    cfn_type: &str,
    deps: Option<&BTreeSet<String>>,
) -> Option<Value> {
    match cfn_type {
        "AWS::CloudFront::Distribution" => Some(build_cfn_cloudfront(ctx, node, lid, deps)),
        "AWS::ApiGatewayV2::Api" => Some(build_cfn_apigw(ctx, node, lid, deps)),
        "AWS::WAFv2::WebACL" => Some(build_cfn_waf(node, deps)),
        "AWS::EKS::Cluster" | "AWS::ECS::Cluster" | "AWS::ECS::Service" => {
            Some(build_cfn_container_node(ctx, node, lid, cfn_type, deps))
        }
        _ => None,
    }
}

pub(super) fn emit_cfn_bedrock_nodes(
    ctx: &mut CfnExtraCtx<'_>,
    bedrock_targets: &BTreeSet<String>,
) {
    for node in &ctx.page.topology.nodes {
        let is_mapped = ctx
            .node_tf_type
            .get(&node.id)
            .is_some_and(|t| t.starts_with("aws_bedrock_"));
        if !bedrock_targets.contains(&node.id) && !is_mapped {
            continue;
        }

        let gr_raw = node_str_arg(node, &["guardrail_id"]);
        let gr_valid = gr_raw.as_deref().filter(|v| !is_placeholder_value(v));
        let gr_enabled = node_bool_arg(node, &["guardrails_enabled"]);
        let has_policy = [
            "guardrail_policy",
            "content_policy_config",
            "topic_policy_config",
            "blocked_input_messaging",
            "blocked_outputs_messaging",
        ]
        .iter()
        .any(|k| node_val_arg(node, &[k]).is_some());

        if gr_raw.is_some() && gr_valid.is_none() {
            ctx.warnings.push(IacWarning {
                code: "IAC_BEDROCK_GUARDRAIL_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CFN Bedrock '{}' specifies placeholder guardrail_id; AWS::Bedrock::Guardrail omitted",
                    node.id
                ),
            });
        } else if gr_enabled != Some(false) && (gr_valid.is_some() || has_policy) {
            let is_external_arn = gr_valid.is_some_and(|v| v.starts_with("arn:aws:bedrock:"));
            if !is_external_arn || has_policy {
                let gr_lid = cfn_logical_id("BedrockGuardrail", &node.id, ctx.used_ids);
                let gr_name = node_str_arg(node, &["guardrail_name"])
                    .filter(|s| !is_placeholder_value(s))
                    .or_else(|| {
                        gr_valid
                            .filter(|v| !v.starts_with("arn:"))
                            .map(str::to_string)
                    })
                    .map(|s| redact_untrusted_text(&s))
                    .unwrap_or_else(|| format!("{}-guardrail", redact_untrusted_text(&node.id)));
                let blocked_in = node_str_arg(node, &["blocked_input_messaging"])
                    .filter(|s| !is_placeholder_value(s))
                    .map(|s| redact_untrusted_text(&s))
                    .unwrap_or_else(|| {
                        "Input blocked by configured Bedrock guardrail.".to_string()
                    });
                let blocked_out = node_str_arg(node, &["blocked_outputs_messaging"])
                    .filter(|s| !is_placeholder_value(s))
                    .map(|s| redact_untrusted_text(&s))
                    .unwrap_or_else(|| {
                        "Output blocked by configured Bedrock guardrail.".to_string()
                    });

                let mut props = Map::new();
                props.insert("Name".to_string(), json!(gr_name));
                props.insert("BlockedInputMessaging".to_string(), json!(blocked_in));
                props.insert("BlockedOutputsMessaging".to_string(), json!(blocked_out));
                if let Some(cp) = node_val_arg(node, &["content_policy_config"]) {
                    props.insert("ContentPolicyConfig".to_string(), cp);
                }
                if let Some(tp) = node_val_arg(node, &["topic_policy_config"]) {
                    props.insert("TopicPolicyConfig".to_string(), tp);
                }
                ctx.resources.insert(
                    gr_lid.clone(),
                    wrap_cfn_resource("AWS::Bedrock::Guardrail", props, None),
                );
                ctx.mapped_resources
                    .push(format!("AWS::Bedrock::Guardrail.{gr_lid}"));
            }
        } else if gr_enabled == Some(true) {
            ctx.warnings.push(IacWarning {
                code: "IAC_BEDROCK_GUARDRAIL_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CFN Bedrock '{}' sets guardrails_enabled=true without guardrail_id or policy; AWS::Bedrock::Guardrail omitted",
                    node.id
                ),
            });
        }

        if node_bool_arg(node, &["invocation_logging_enabled"]) == Some(true) {
            ctx.warnings.push(IacWarning {
                code: "IAC_CFN_BEDROCK_LOGGING_UNSUPPORTED".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CloudFormation has no native AWS::Bedrock::ModelInvocationLoggingConfiguration resource for '{}'; configure via Terraform or PutModelInvocationLoggingConfiguration API",
                    node.id
                ),
            });
        }
    }
}

fn build_cfn_container_node(
    ctx: &mut CfnExtraCtx<'_>,
    node: &Node,
    lid: &str,
    cfn_type: &str,
    deps: Option<&BTreeSet<String>>,
) -> Value {
    let vpc_id = find_ancestor_vpc(&node.parent, &ctx.page.topology.containers);
    let mut subnet_refs = Vec::new();
    let mut azs = BTreeSet::new();
    for c in &ctx.page.topology.containers {
        if c.kind != ContainerKind::PrivateSubnet {
            continue;
        }
        let c_vpc = find_ancestor_vpc(&c.parent, &ctx.page.topology.containers);
        let matches = match (vpc_id, c_vpc) {
            (Some(v), Some(cv)) => v == cv,
            (Some(_), None) => false,
            (None, _) => true,
        };
        if matches {
            if let Some(slid) = ctx.elem_to_logical.get(&c.id) {
                subnet_refs.push(json!({ "Ref": slid }));
            }
            if let Some(az) = resolve_subnet_az_key(c, &ctx.page.topology.containers) {
                azs.insert(az);
            }
        }
    }
    let explicit_subnets: Vec<Value> = node_str_list_arg(node, &["subnet_ids", "subnets"])
        .into_iter()
        .filter(|s| !is_placeholder_value(s))
        .map(|s| json!(redact_untrusted_text(&s)))
        .collect();
    let final_subnets = if !explicit_subnets.is_empty() {
        explicit_subnets
    } else {
        subnet_refs
    };
    let distinct_azs = azs
        .len()
        .max(node_str_list_arg(node, &["availability_zones"]).len())
        .max(node_u64_arg(node, &["az_count"]).unwrap_or(0) as usize);

    if final_subnets.is_empty() || distinct_azs < 2 {
        ctx.warnings.push(IacWarning {
            code: "IAC_CONTAINER_MULTIAZ_INCOMPLETE".to_string(),
            element_id: node.id.clone(),
            message: format!(
                "CFN container '{}' has < 2 distinct AZ private subnets; no subnets fabricated",
                node.id
            ),
        });
    }

    let desired_count = node_u64_arg(node, &["desired_count"]);
    let mut props = Map::new();
    match cfn_type {
        "AWS::EKS::Cluster" => {
            props.insert(
                "Name".to_string(),
                json!(redact_untrusted_text(&node.label)),
            );
            props.insert("RoleArn".to_string(), json!("<attach-eks-role-arn>"));
            props.insert(
                "ResourcesVpcConfig".to_string(),
                json!({ "SubnetIds": final_subnets }),
            );
            if let Some(dc) = desired_count {
                let ng_lid = cfn_logical_id("EksNodegroup", &node.id, ctx.used_ids);
                ctx.resources.insert(
                    ng_lid.clone(),
                    json!({
                        "Type": "AWS::EKS::Nodegroup",
                        "Properties": {
                            "ClusterName": { "Ref": lid },
                            "NodeRole": "<attach-eks-node-role-arn>",
                            "Subnets": final_subnets,
                            "ScalingConfig": { "DesiredSize": dc, "MaxSize": dc.max(2), "MinSize": dc.min(1) }
                        }
                    }),
                );
                ctx.mapped_resources
                    .push(format!("AWS::EKS::Nodegroup.{ng_lid}"));
            }
        }
        "AWS::ECS::Cluster" => {
            props.insert(
                "ClusterName".to_string(),
                json!(redact_untrusted_text(&node.label)),
            );
            if desired_count.is_some() || !final_subnets.is_empty() {
                let svc_lid = cfn_logical_id("EcsService", &node.id, ctx.used_ids);
                let mut svc_props = Map::new();
                svc_props.insert("Cluster".to_string(), json!({ "Ref": lid }));
                svc_props.insert("LaunchType".to_string(), json!("FARGATE"));
                if let Some(dc) = desired_count {
                    svc_props.insert("DesiredCount".to_string(), json!(dc));
                }
                if !final_subnets.is_empty() {
                    svc_props.insert(
                        "NetworkConfiguration".to_string(),
                        json!({ "AwsvpcConfiguration": { "Subnets": final_subnets, "AssignPublicIp": "DISABLED" } }),
                    );
                }
                ctx.resources.insert(
                    svc_lid.clone(),
                    json!({ "Type": "AWS::ECS::Service", "Properties": svc_props }),
                );
                ctx.mapped_resources
                    .push(format!("AWS::ECS::Service.{svc_lid}"));
            }
        }
        _ => {
            props.insert("LaunchType".to_string(), json!("FARGATE"));
            if let Some(dc) = desired_count {
                props.insert("DesiredCount".to_string(), json!(dc));
            }
            if !final_subnets.is_empty() {
                props.insert(
                    "NetworkConfiguration".to_string(),
                    json!({ "AwsvpcConfiguration": { "Subnets": final_subnets, "AssignPublicIp": "DISABLED" } }),
                );
            }
        }
    }
    wrap_cfn_resource(cfn_type, props, deps)
}

pub(super) fn find_cfn_peer<'a>(
    page: &'a ArchitecturePage,
    node_tf_type: &BTreeMap<String, String>,
    elem_to_logical: &'a BTreeMap<String, String>,
    node_id: &str,
    target_tf: &str,
    prefer_outgoing: bool,
) -> Option<(&'a Node, &'a str)> {
    for e in &page.topology.edges {
        if e.from == node_id && node_tf_type.get(&e.to).map(String::as_str) == Some(target_tf) {
            let n = page.topology.nodes.iter().find(|n| n.id == e.to)?;
            let l = elem_to_logical.get(&e.to).map(String::as_str)?;
            return Some((n, l));
        }
        if !prefer_outgoing
            && e.to == node_id
            && node_tf_type.get(&e.from).map(String::as_str) == Some(target_tf)
        {
            let n = page.topology.nodes.iter().find(|n| n.id == e.from)?;
            let l = elem_to_logical.get(&e.from).map(String::as_str)?;
            return Some((n, l));
        }
    }
    if prefer_outgoing {
        for e in &page.topology.edges {
            if e.to == node_id && node_tf_type.get(&e.from).map(String::as_str) == Some(target_tf) {
                let n = page.topology.nodes.iter().find(|n| n.id == e.from)?;
                let l = elem_to_logical.get(&e.from).map(String::as_str)?;
                return Some((n, l));
            }
        }
    }
    None
}

pub(super) fn find_cfn_auth_peer<'a>(
    page: &'a ArchitecturePage,
    node_tf_type: &BTreeMap<String, String>,
    elem_to_logical: &'a BTreeMap<String, String>,
    node_id: &str,
    target_tf: &str,
) -> Option<(&'a Node, &'a str)> {
    for e in &page.topology.edges {
        if e.relation != Some(EdgeRelation::Auth) {
            continue;
        }
        let peer_id = if e.from == node_id {
            &e.to
        } else if e.to == node_id {
            &e.from
        } else {
            continue;
        };
        if node_tf_type.get(peer_id).map(String::as_str) == Some(target_tf) {
            let n = page.topology.nodes.iter().find(|n| n.id == *peer_id)?;
            let l = elem_to_logical.get(peer_id).map(String::as_str)?;
            return Some((n, l));
        }
    }
    None
}
