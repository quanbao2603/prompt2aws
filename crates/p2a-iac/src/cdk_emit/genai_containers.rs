use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, ContainerKind, EdgeRelation, Node};

use super::constructs::{pascal_ident, sanitize_ts_string, unique_ts_var};
use super::edge::{
    emit_cdk_apigw, emit_cdk_cloudfront, emit_cdk_cognito, emit_cdk_waf, CdkExtraCtx,
};
use crate::hcl_emit::{
    is_placeholder_value, node_bool_arg, node_str_arg, node_str_list_arg, node_u64_arg,
    node_val_arg, resolve_subnet_az_key,
};
use crate::hygiene::redact_untrusted_text;
use crate::mapping::find_ancestor_vpc;
use crate::types::IacWarning;

pub(super) fn emit_cdk_edge_genai_container_node(
    ctx: &mut CdkExtraCtx<'_>,
    body: &mut String,
    node: &Node,
    tf_type: &str,
    var: &str,
    vpc_var: Option<&str>,
) -> bool {
    match tf_type {
        "aws_cloudfront_distribution" => {
            emit_cdk_cloudfront(ctx, body, node, var);
            true
        }
        "aws_apigatewayv2_api" => {
            emit_cdk_apigw(ctx, body, node, var);
            true
        }
        "aws_wafv2_web_acl" => {
            emit_cdk_waf(ctx, body, node, var);
            true
        }
        "aws_cognito_user_pool" => {
            emit_cdk_cognito(ctx, body, node, var);
            true
        }
        "aws_ecs_cluster" | "aws_ecs_service" | "aws_ecs_task_definition" | "aws_eks_cluster" => {
            emit_cdk_container_node(ctx, body, node, tf_type, var, vpc_var);
            true
        }
        _ => false,
    }
}

pub(super) fn emit_cdk_bedrock_nodes(
    ctx: &mut CdkExtraCtx<'_>,
    body: &mut String,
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
                    "CDK Bedrock '{}' specifies placeholder guardrail_id; CfnGuardrail omitted",
                    node.id
                ),
            });
        } else if gr_enabled != Some(false) && (gr_valid.is_some() || has_policy) {
            let is_ext_arn = gr_valid.is_some_and(|v| v.starts_with("arn:aws:bedrock:"));
            if !is_ext_arn || has_policy {
                ctx.imports.insert("aws_bedrock as bedrock");
                let var = unique_ts_var("guardrail", &node.id, ctx.used_vars);
                let lid = format!("{}Guardrail", pascal_ident(&node.id, "Bedrock"));
                let name = node_str_arg(node, &["guardrail_name"])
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
                let _ = writeln!(
                    body,
                    "    const {var} = new bedrock.CfnGuardrail(this, '{lid}', {{\n      name: '{}',\n      blockedInputMessaging: '{}',\n      blockedOutputsMessaging: '{}',\n    }});",
                    sanitize_ts_string(&name),
                    sanitize_ts_string(&blocked_in),
                    sanitize_ts_string(&blocked_out),
                );
                ctx.mapped_resources
                    .push(format!("cdk:bedrock.CfnGuardrail.{}", node.id));
            }
        } else if gr_enabled == Some(true) {
            ctx.warnings.push(IacWarning {
                code: "IAC_BEDROCK_GUARDRAIL_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CDK Bedrock '{}' sets guardrails_enabled=true without guardrail_id or policy; CfnGuardrail omitted",
                    node.id
                ),
            });
        }

        if node_bool_arg(node, &["invocation_logging_enabled"]) == Some(true) {
            ctx.warnings.push(IacWarning {
                code: "IAC_CDK_BEDROCK_LOGGING_UNSUPPORTED".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "CloudFormation/CDK lacks native CfnModelInvocationLoggingConfiguration for '{}'; configure via Terraform",
                    node.id
                ),
            });
        }
    }
}

fn emit_cdk_container_node(
    ctx: &mut CdkExtraCtx<'_>,
    body: &mut String,
    node: &Node,
    tf_type: &str,
    var: &str,
    vpc_var: Option<&str>,
) {
    let lid = pascal_ident(&node.id, "Cluster");
    let explicit_subs: Vec<String> = node_str_list_arg(node, &["subnet_ids", "subnets"])
        .into_iter()
        .filter(|s| !is_placeholder_value(s))
        .map(|s| format!("'{}'", sanitize_ts_string(&redact_untrusted_text(&s))))
        .collect();
    let vpc_id = find_ancestor_vpc(&node.parent, &ctx.page.topology.containers);
    let mut azs = BTreeSet::new();
    for c in &ctx.page.topology.containers {
        if c.kind == ContainerKind::PrivateSubnet
            && (vpc_id.is_none()
                || find_ancestor_vpc(&c.parent, &ctx.page.topology.containers) == vpc_id)
        {
            if let Some(az) = resolve_subnet_az_key(c, &ctx.page.topology.containers) {
                azs.insert(az);
            }
        }
    }
    let distinct_azs = azs
        .len()
        .max(node_str_list_arg(node, &["availability_zones"]).len())
        .max(node_u64_arg(node, &["az_count"]).unwrap_or(0) as usize);
    let subnets_expr = if !explicit_subs.is_empty() {
        Some(format!("[{}]", explicit_subs.join(", ")))
    } else if let Some(vv) = vpc_var {
        ctx.imports.insert("aws_ec2 as ec2");
        Some(format!(
            "{vv}.selectSubnets({{ subnetType: ec2.SubnetType.PRIVATE_WITH_EGRESS }}).subnetIds"
        ))
    } else {
        None
    };
    if subnets_expr.is_none() || distinct_azs < 2 {
        ctx.warnings.push(IacWarning {
            code: "IAC_CONTAINER_MULTIAZ_INCOMPLETE".to_string(),
            element_id: node.id.clone(),
            message: format!(
                "CDK container '{}' has < 2 distinct AZ private subnets; no subnets fabricated",
                node.id
            ),
        });
    }
    let desired = node_u64_arg(node, &["desired_count"]);
    if tf_type == "aws_eks_cluster" {
        ctx.imports.insert("aws_eks as eks");
        let subs = subnets_expr.unwrap_or_else(|| "[]".to_string());
        let _ = writeln!(
            body,
            "    const {var} = new eks.CfnCluster(this, '{lid}', {{\n      name: '{}',\n      roleArn: '<attach-eks-role-arn>',\n      resourcesVpcConfig: {{ subnetIds: {subs} }},\n    }});",
            sanitize_ts_string(&redact_untrusted_text(&node.label)),
        );
        ctx.mapped_resources
            .push(format!("cdk:eks.CfnCluster.{}", node.id));
        if let Some(dc) = desired {
            let ng_var = unique_ts_var("nodegroup", &node.id, ctx.used_vars);
            let _ = writeln!(
                body,
                "    const {ng_var} = new eks.CfnNodegroup(this, '{lid}Nodegroup', {{\n      clusterName: {var}.ref,\n      nodeRole: '<attach-eks-node-role-arn>',\n      subnets: {subs},\n      scalingConfig: {{ desiredSize: {dc}, maxSize: {}, minSize: {} }},\n    }});",
                dc.max(2),
                dc.min(1),
            );
            ctx.mapped_resources
                .push(format!("cdk:eks.CfnNodegroup.{}", node.id));
        }
    } else {
        ctx.imports.insert("aws_ecs as ecs");
        let vpc_prop = vpc_var
            .map(|v| format!(" {{ vpc: {v} }}"))
            .unwrap_or_else(|| " {}".to_string());
        let _ = writeln!(
            body,
            "    const {var} = new ecs.Cluster(this, '{lid}',{vpc_prop});"
        );
        ctx.mapped_resources
            .push(format!("cdk:ecs.Cluster.{}", node.id));
        if desired.is_some() || subnets_expr.is_some() {
            let svc_var = unique_ts_var("service", &node.id, ctx.used_vars);
            let dc_line = desired
                .map(|d| format!("\n      desiredCount: {d},"))
                .unwrap_or_default();
            let net_line = subnets_expr
                .map(|s| format!("\n      networkConfiguration: {{ awsvpcConfiguration: {{ subnets: {s}, assignPublicIp: 'DISABLED' }} }},"))
                .unwrap_or_default();
            let _ = writeln!(
                body,
                "    const {svc_var} = new ecs.CfnService(this, '{lid}Service', {{\n      cluster: {var}.clusterName,\n      launchType: 'FARGATE',{dc_line}{net_line}\n    }});",
            );
            ctx.mapped_resources
                .push(format!("cdk:ecs.CfnService.{}", node.id));
        }
    }
}

pub(super) fn find_cdk_peer<'a>(
    page: &'a ArchitecturePage,
    node_tf_type: &BTreeMap<String, String>,
    node_var_by_id: &'a BTreeMap<String, String>,
    node_id: &str,
    target_tf: &str,
    prefer_outgoing: bool,
) -> Option<(&'a Node, &'a str)> {
    for e in &page.topology.edges {
        if e.from == node_id && node_tf_type.get(&e.to).map(String::as_str) == Some(target_tf) {
            let n = page.topology.nodes.iter().find(|n| n.id == e.to)?;
            let v = node_var_by_id.get(&e.to).map(String::as_str)?;
            return Some((n, v));
        }
        if !prefer_outgoing
            && e.to == node_id
            && node_tf_type.get(&e.from).map(String::as_str) == Some(target_tf)
        {
            let n = page.topology.nodes.iter().find(|n| n.id == e.from)?;
            let v = node_var_by_id.get(&e.from).map(String::as_str)?;
            return Some((n, v));
        }
    }
    if prefer_outgoing {
        for e in &page.topology.edges {
            if e.to == node_id && node_tf_type.get(&e.from).map(String::as_str) == Some(target_tf) {
                let n = page.topology.nodes.iter().find(|n| n.id == e.from)?;
                let v = node_var_by_id.get(&e.from).map(String::as_str)?;
                return Some((n, v));
            }
        }
    }
    None
}

pub(super) fn find_cdk_auth_peer<'a>(
    page: &'a ArchitecturePage,
    node_tf_type: &BTreeMap<String, String>,
    node_var_by_id: &'a BTreeMap<String, String>,
    node_id: &str,
    target_tf: &str,
) -> Option<(&'a Node, &'a str)> {
    for e in &page.topology.edges {
        if e.relation != Some(EdgeRelation::Auth) {
            continue;
        }
        let pid = if e.from == node_id {
            &e.to
        } else if e.to == node_id {
            &e.from
        } else {
            continue;
        };
        if node_tf_type.get(pid).map(String::as_str) == Some(target_tf) {
            let n = page.topology.nodes.iter().find(|n| n.id == *pid)?;
            let v = node_var_by_id.get(pid).map(String::as_str)?;
            return Some((n, v));
        }
    }
    None
}
