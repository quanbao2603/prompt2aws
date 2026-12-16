use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, Node};

use super::constructs::{pascal_ident, sanitize_ts_string, unique_ts_var};
use crate::descriptors::by_tf_type;
use crate::model_helpers::find_ancestor_vpc;

pub(super) struct CdkWiringCtx<'a> {
    pub(super) page: &'a ArchitecturePage,
    pub(super) node_tf_type: &'a BTreeMap<String, String>,
    pub(super) vpc_var_by_id: &'a BTreeMap<String, String>,
    pub(super) node_var_by_id: &'a BTreeMap<String, String>,
    pub(super) sg_var_by_node: &'a mut BTreeMap<String, String>,
    pub(super) used_vars: &'a mut BTreeSet<String>,
    pub(super) imports: &'a mut BTreeSet<&'static str>,
    pub(super) mapped_resources: &'a mut Vec<String>,
}

pub(super) fn emit_cdk_edge_wiring(ctx: &mut CdkWiringCtx<'_>, body: &mut String) {
    let nodes_by_id: BTreeMap<&str, &Node> = ctx
        .page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    for edge in &ctx.page.topology.edges {
        let (Some(&from_node), Some(&to_node)) = (
            nodes_by_id.get(edge.from.as_str()),
            nodes_by_id.get(edge.to.as_str()),
        ) else {
            continue;
        };
        let (Some(from_tf), Some(to_tf)) = (
            ctx.node_tf_type.get(&from_node.id).map(String::as_str),
            ctx.node_tf_type.get(&to_node.id).map(String::as_str),
        ) else {
            continue;
        };

        if let (Some(src_vpc), Some(dst_vpc)) = (
            find_ancestor_vpc(&from_node.parent, &ctx.page.topology.containers)
                .and_then(|v| ctx.vpc_var_by_id.get(v)),
            find_ancestor_vpc(&to_node.parent, &ctx.page.topology.containers)
                .and_then(|v| ctx.vpc_var_by_id.get(v)),
        ) {
            let port = by_tf_type(to_tf)
                .and_then(|d| d.security_pattern)
                .and_then(|s| s.cdk_sg_port);
            if let Some(p) = port {
                ctx.imports.insert("aws_ec2 as ec2");
                let src_sg = ensure_cdk_sg(
                    body,
                    &from_node.id,
                    src_vpc,
                    ctx.sg_var_by_node,
                    ctx.used_vars,
                    ctx.mapped_resources,
                );
                let dst_sg = ensure_cdk_sg(
                    body,
                    &to_node.id,
                    dst_vpc,
                    ctx.sg_var_by_node,
                    ctx.used_vars,
                    ctx.mapped_resources,
                );
                let _ = writeln!(body, "    {dst_sg}.addIngressRule({src_sg}, ec2.Port.tcp({p}), 'Allow tier traffic from {}');", sanitize_ts_string(&from_node.id));
            }
        }

        let caller_principal = by_tf_type(from_tf)
            .and_then(|d| d.iam_default_actions)
            .filter(|i| i.cfn_cdk_caller)
            .and_then(|i| i.compute_principal);
        let target_spec = by_tf_type(to_tf).and_then(|d| {
            let iam = d.iam_default_actions.filter(|i| i.cfn_starter_enabled)?;
            let arn_attr = d.cdk_construct.and_then(|c| c.arn_attr)?;
            Some((iam, arn_attr))
        });
        if let (Some(principal), Some((target_iam, arn_attr))) = (caller_principal, target_spec) {
            if let (Some(src_var), Some(dst_var)) = (
                ctx.node_var_by_id.get(&from_node.id),
                ctx.node_var_by_id.get(&to_node.id),
            ) {
                ctx.imports.insert("aws_iam as iam");
                let actions = format!(
                    "[{}]",
                    target_iam
                        .starter_actions
                        .iter()
                        .map(|a| format!("'{a}'"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                let arn_expr = format!("{dst_var}.{arn_attr}");
                if principal == "lambda.amazonaws.com" {
                    let _ = writeln!(body, "    {src_var}.addToRolePolicy(new iam.PolicyStatement({{ effect: iam.Effect.ALLOW, actions: {actions}, resources: [{arn_expr}] }}));");
                } else {
                    let role_var = unique_ts_var(
                        "role",
                        &format!("{}_{}", from_node.id, to_node.id),
                        ctx.used_vars,
                    );
                    let role_lid =
                        pascal_ident(&format!("{}_{}_Role", from_node.id, to_node.id), "Role");
                    let _ = writeln!(
                        body,
                        "    const {role_var} = new iam.Role(this, '{role_lid}', {{ assumedBy: new iam.ServicePrincipal('{principal}') }});\n    {role_var}.addToPolicy(new iam.PolicyStatement({{ effect: iam.Effect.ALLOW, actions: {actions}, resources: [{arn_expr}] }}));"
                    );
                }
            }
        }
    }
}

fn ensure_cdk_sg(
    body: &mut String,
    node_id: &str,
    vpc_var: &str,
    sg_var_by_node: &mut BTreeMap<String, String>,
    used_vars: &mut BTreeSet<String>,
    mapped_resources: &mut Vec<String>,
) -> String {
    if let Some(existing) = sg_var_by_node.get(node_id) {
        return existing.clone();
    }
    let sg_var = unique_ts_var("sg", node_id, used_vars);
    let sg_lid = pascal_ident(node_id, "Sg");
    let _ = writeln!(body, "    const {sg_var} = new ec2.SecurityGroup(this, '{sg_lid}Sg', {{ vpc: {vpc_var}, allowAllOutbound: true }});");
    sg_var_by_node.insert(node_id.to_string(), sg_var.clone());
    mapped_resources.push(format!("cdk:ec2.SecurityGroup.{node_id}"));
    sg_var
}
