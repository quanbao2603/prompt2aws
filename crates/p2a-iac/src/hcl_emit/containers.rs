use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::context::HclResourceCtx;
use super::{escape_hcl, MainTfEmitter};
use crate::checks::redact_untrusted_text;
use crate::descriptors::{by_tf_type, descriptor, AwsResourceKey};
use crate::model_helpers::{
    find_ancestor_vpc, find_connected_peer, has_connected_type, is_placeholder_value,
    node_str_list_arg, node_u64_arg, PeerLookup,
};
use crate::types::IacWarning;

impl MainTfEmitter {
    pub(super) fn emit_ecs_eks_body(
        &mut self,
        ctx: &HclResourceCtx<'_>,
        companion_hcl: &mut String,
        skip_args: &mut BTreeSet<&'static str>,
    ) {
        let HclResourceCtx {
            page,
            node_tf_type,
            tf_type,
            ident,
            node,
            subnets,
            ..
        } = *ctx;
        skip_args.extend([
            "desired_count",
            "az_count",
            "subnet_ids",
            "subnets",
            "availability_zones",
        ]);
        let vpc_id = find_ancestor_vpc(&node.parent, &page.topology.containers);
        let (vpc_priv_refs, vpc_azs) = subnets.private_for_vpc(vpc_id);
        let explicit_subnets: Vec<String> = node_str_list_arg(node, &["subnet_ids", "subnets"])
            .into_iter()
            .filter(|s| !is_placeholder_value(s))
            .collect();
        let subnet_prefix = format!("{}.", descriptor(AwsResourceKey::Subnet).tf_type);
        let resolved_subnet_exprs: Vec<String> = if !explicit_subnets.is_empty() {
            explicit_subnets
                .iter()
                .map(|s| {
                    if s.starts_with(&subnet_prefix) || s.starts_with("var.") {
                        s.clone()
                    } else {
                        format!("\"{}\"", escape_hcl(&redact_untrusted_text(s)))
                    }
                })
                .collect()
        } else {
            vpc_priv_refs.clone()
        };

        let explicit_az_list = node_str_list_arg(node, &["availability_zones"]);
        let explicit_az_count = node_u64_arg(node, &["az_count"]);
        let distinct_azs = vpc_azs
            .len()
            .max(explicit_az_list.len())
            .max(explicit_az_count.unwrap_or(0) as usize);

        if resolved_subnet_exprs.is_empty() || distinct_azs < 2 {
            self.warnings.push(IacWarning {
                code: "IAC_CONTAINER_MULTIAZ_INCOMPLETE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "Container workload '{}' has < 2 distinct AZ private subnets (found {} subnet(s), {} AZ(s)); no subnets fabricated",
                    node.id,
                    resolved_subnet_exprs.len(),
                    distinct_azs
                ),
            });
        }

        let desired_count = node_u64_arg(node, &["desired_count"]);
        let subnet_list_hcl = format!("[{}]", resolved_subnet_exprs.join(", "));
        let safe_label = redact_untrusted_text(&node.label);

        let key = by_tf_type(tf_type).map(|d| d.key);
        let eks_tf = descriptor(AwsResourceKey::EksCluster).tf_type;
        let eks_ng_tf = descriptor(AwsResourceKey::EksNodeGroup).tf_type;
        let ecs_cluster_tf = descriptor(AwsResourceKey::EcsCluster).tf_type;
        let ecs_svc_tf = descriptor(AwsResourceKey::EcsService).tf_type;

        match key {
            Some(AwsResourceKey::EksCluster) => {
                let _ = writeln!(
                    self.main_tf,
                    "  name     = \"${{var.project_name}}-{ident}\"\n  role_arn = \"<attach-eks-role-arn>\"\n  vpc_config {{\n    subnet_ids = {subnet_list_hcl}\n  }}"
                );
                if let Some(dc) = desired_count {
                    let ng_ident = format!("{ident}_nodes");
                    let min_sz = dc.min(1);
                    let max_sz = dc.max(2);
                    let _ = writeln!(
                        companion_hcl,
                        "resource \"{eks_ng_tf}\" \"{ng_ident}\" {{\n  cluster_name    = {eks_tf}.{ident}.name\n  node_group_name = \"${{var.project_name}}-{ident}-nodes\"\n  node_role_arn   = \"<attach-eks-node-role-arn>\"\n  subnet_ids      = {subnet_list_hcl}\n  scaling_config {{\n    desired_size = {dc}\n    max_size     = {max_sz}\n    min_size     = {min_sz}\n  }}\n  tags = {{\n    Name      = \"{} Node Group\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                        escape_hcl(&safe_label)
                    );
                    self.mapped_resources
                        .push(format!("{eks_ng_tf}.{ng_ident}"));
                }
            }
            Some(AwsResourceKey::EcsCluster) => {
                let _ = writeln!(self.main_tf, "  name = \"${{var.project_name}}-{ident}\"");
                let has_explicit_svc = has_connected_type(page, node_tf_type, &node.id, ecs_svc_tf);
                if !has_explicit_svc
                    && (desired_count.is_some() || !resolved_subnet_exprs.is_empty())
                {
                    let svc_ident = format!("{ident}_service");
                    let dc_line = desired_count
                        .map(|dc| format!("\n  desired_count   = {dc}"))
                        .unwrap_or_default();
                    let net_block = if !resolved_subnet_exprs.is_empty() {
                        format!(
                            "\n  network_configuration {{\n    subnets          = {subnet_list_hcl}\n    assign_public_ip = false\n  }}"
                        )
                    } else {
                        String::new()
                    };
                    let _ = writeln!(
                        companion_hcl,
                        "resource \"{ecs_svc_tf}\" \"{svc_ident}\" {{\n  name            = \"${{var.project_name}}-{ident}-svc\"\n  cluster         = {ecs_cluster_tf}.{ident}.id\n  launch_type     = \"FARGATE\"{dc_line}{net_block}\n  tags = {{\n    Name      = \"{} Service\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                        escape_hcl(&safe_label)
                    );
                    self.mapped_resources
                        .push(format!("{ecs_svc_tf}.{svc_ident}"));
                }
            }
            Some(AwsResourceKey::EcsService) => {
                let lookup = PeerLookup {
                    page,
                    node_tf_type,
                    ref_by_id: &self.tf_ref_by_element,
                };
                let cluster_expr = find_connected_peer(&lookup, &node.id, ecs_cluster_tf, false)
                    .map(|(_, addr)| format!("{addr}.id"))
                    .unwrap_or_else(|| "\"<attach-ecs-cluster-arn>\"".to_string());
                let dc_line = desired_count
                    .map(|dc| format!("\n  desired_count   = {dc}"))
                    .unwrap_or_default();
                let net_block = if !resolved_subnet_exprs.is_empty() {
                    format!(
                        "\n  network_configuration {{\n    subnets          = {subnet_list_hcl}\n    assign_public_ip = false\n  }}"
                    )
                } else {
                    String::new()
                };
                let _ = writeln!(
                    self.main_tf,
                    "  name            = \"${{var.project_name}}-{ident}\"\n  cluster         = {cluster_expr}\n  launch_type     = \"FARGATE\"{dc_line}{net_block}"
                );
            }
            _ => {}
        }
    }
}
