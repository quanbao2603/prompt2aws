use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, EdgeRelation, Node};

use super::{
    escape_hcl, is_placeholder_value, node_str_list_arg, node_u64_arg, MainTfEmitter, SubnetRefs,
};
use crate::hygiene::redact_untrusted_text;
use crate::mapping::find_ancestor_vpc;
use crate::types::IacWarning;

impl MainTfEmitter {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_ecs_eks_body(
        &mut self,
        page: &ArchitecturePage,
        node_tf_type: &BTreeMap<String, String>,
        tf_type: &str,
        ident: &str,
        node: &Node,
        subnets: &SubnetRefs,
        companion_hcl: &mut String,
        skip_args: &mut BTreeSet<&'static str>,
    ) {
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
        let resolved_subnet_exprs: Vec<String> = if !explicit_subnets.is_empty() {
            explicit_subnets
                .iter()
                .map(|s| {
                    if s.starts_with("aws_subnet.") || s.starts_with("var.") {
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

        match tf_type {
            "aws_eks_cluster" => {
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
                        "resource \"aws_eks_node_group\" \"{ng_ident}\" {{\n  cluster_name    = aws_eks_cluster.{ident}.name\n  node_group_name = \"${{var.project_name}}-{ident}-nodes\"\n  node_role_arn   = \"<attach-eks-node-role-arn>\"\n  subnet_ids      = {subnet_list_hcl}\n  scaling_config {{\n    desired_size = {dc}\n    max_size     = {max_sz}\n    min_size     = {min_sz}\n  }}\n  tags = {{\n    Name      = \"{} Node Group\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                        escape_hcl(&safe_label)
                    );
                    self.mapped_resources
                        .push(format!("aws_eks_node_group.{ng_ident}"));
                }
            }
            "aws_ecs_cluster" => {
                let _ = writeln!(self.main_tf, "  name = \"${{var.project_name}}-{ident}\"");
                let has_explicit_svc =
                    has_connected_type(page, node_tf_type, &node.id, "aws_ecs_service");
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
                        "resource \"aws_ecs_service\" \"{svc_ident}\" {{\n  name            = \"${{var.project_name}}-{ident}-svc\"\n  cluster         = aws_ecs_cluster.{ident}.id\n  launch_type     = \"FARGATE\"{dc_line}{net_block}\n  tags = {{\n    Name      = \"{} Service\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                        escape_hcl(&safe_label)
                    );
                    self.mapped_resources
                        .push(format!("aws_ecs_service.{svc_ident}"));
                }
            }
            "aws_ecs_service" => {
                let cluster_expr = find_connected_peer(
                    page,
                    node_tf_type,
                    &self.tf_ref_by_element,
                    &node.id,
                    "aws_ecs_cluster",
                    false,
                )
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

pub(super) fn find_connected_peer<'a>(
    page: &'a ArchitecturePage,
    node_tf_type: &'a BTreeMap<String, String>,
    tf_ref_by_element: &'a BTreeMap<String, String>,
    node_id: &str,
    target_tf_type: &str,
    prefer_outgoing: bool,
) -> Option<(&'a Node, &'a str)> {
    let mut candidates: Vec<&str> = Vec::new();
    for e in &page.topology.edges {
        if e.from == node_id && node_tf_type.get(&e.to).map(String::as_str) == Some(target_tf_type)
        {
            candidates.push(e.to.as_str());
        } else if !prefer_outgoing
            && e.to == node_id
            && node_tf_type.get(&e.from).map(String::as_str) == Some(target_tf_type)
        {
            candidates.push(e.from.as_str());
        }
    }
    if candidates.is_empty() && prefer_outgoing {
        for e in &page.topology.edges {
            if e.to == node_id
                && node_tf_type.get(&e.from).map(String::as_str) == Some(target_tf_type)
            {
                candidates.push(e.from.as_str());
            }
        }
    }
    let peer_id = candidates.into_iter().next()?;
    let peer_node = page.topology.nodes.iter().find(|n| n.id == peer_id)?;
    let peer_addr = tf_ref_by_element.get(peer_id).map(String::as_str)?;
    Some((peer_node, peer_addr))
}

pub(super) fn find_auth_peer<'a>(
    page: &'a ArchitecturePage,
    node_tf_type: &'a BTreeMap<String, String>,
    tf_ref_by_element: &'a BTreeMap<String, String>,
    node_id: &str,
    target_tf_type: &str,
) -> Option<(&'a Node, &'a str)> {
    for e in &page.topology.edges {
        if e.relation != Some(EdgeRelation::Auth) {
            continue;
        }
        let peer_id = if e.from == node_id {
            e.to.as_str()
        } else if e.to == node_id {
            e.from.as_str()
        } else {
            continue;
        };
        if node_tf_type.get(peer_id).map(String::as_str) == Some(target_tf_type) {
            let peer_node = page.topology.nodes.iter().find(|n| n.id == peer_id)?;
            let peer_addr = tf_ref_by_element.get(peer_id).map(String::as_str)?;
            return Some((peer_node, peer_addr));
        }
    }
    None
}

fn has_connected_type(
    page: &ArchitecturePage,
    node_tf_type: &BTreeMap<String, String>,
    node_id: &str,
    target_tf_type: &str,
) -> bool {
    page.topology.edges.iter().any(|e| {
        let peer = if e.from == node_id {
            e.to.as_str()
        } else if e.to == node_id {
            e.from.as_str()
        } else {
            return false;
        };
        node_tf_type.get(peer).map(String::as_str) == Some(target_tf_type)
    })
}
