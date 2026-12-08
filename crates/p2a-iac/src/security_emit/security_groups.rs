use std::collections::BTreeSet;
use std::fmt::Write as _;

use p2a_schema::{Container, ContainerKind, EdgeDirection, Node};

use super::SecCtx;
use crate::hcl_emit::{escape_hcl, hcl_ident};
use crate::mapping::find_ancestor_vpc;
use crate::network_emit::allocate_unique_tf_addr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VpcTier {
    LoadBalancer,
    Compute,
    Database,
    Cache,
}

impl<'a> SecCtx<'a> {
    pub(super) fn emit_security_groups(&mut self) {
        let mut seen_rules: BTreeSet<(String, String, u16)> = BTreeSet::new();
        for edge in &self.page.topology.edges {
            let (Some(&from_node), Some(&to_node)) = (
                self.nodes_by_id.get(edge.from.as_str()),
                self.nodes_by_id.get(edge.to.as_str()),
            ) else {
                continue;
            };
            let (Some(from_tf), Some(to_tf)) = (
                self.node_tf_type.get(&from_node.id).map(String::as_str),
                self.node_tf_type.get(&to_node.id).map(String::as_str),
            ) else {
                continue;
            };
            let swap = edge.direction == EdgeDirection::Bidirectional
                && matches!(
                    classify_tier(from_tf),
                    Some(VpcTier::Database | VpcTier::Cache)
                )
                && matches!(
                    classify_tier(to_tf),
                    Some(VpcTier::Compute | VpcTier::LoadBalancer)
                );
            let (caller, caller_tf, server, server_tf) = if swap {
                (to_node, to_tf, from_node, from_tf)
            } else {
                (from_node, from_tf, to_node, to_tf)
            };
            let Some(dst_vpc) = find_ancestor_vpc(&server.parent, &self.page.topology.containers)
            else {
                continue;
            };
            let Some(dst_tier) = classify_tier(server_tf) else {
                continue;
            };
            let src_vpc = find_ancestor_vpc(&caller.parent, &self.page.topology.containers);
            let Some((port, description)) = resolve_tier_rule(
                classify_tier(caller_tf),
                dst_tier,
                server,
                server_tf,
                src_vpc.is_some(),
            ) else {
                continue;
            };

            let dst_sg = self.ensure_node_sg(&server.id, dst_vpc);
            let src_sg_opt = src_vpc.map(|svpc| self.ensure_node_sg(&caller.id, svpc));
            let src_key = src_sg_opt
                .clone()
                .unwrap_or_else(|| "cidr:https".to_string());
            if !seen_rules.insert((dst_sg.clone(), src_key, port)) {
                continue;
            }
            let base_ident = match src_vpc {
                Some(_) => format!(
                    "sgr_{}_{}_{}",
                    hcl_ident(&caller.id),
                    hcl_ident(&server.id),
                    port
                ),
                None => format!("sgr_ingress_{}_{}", hcl_ident(&server.id), port),
            };
            let (rule_ident, rule_addr) = allocate_unique_tf_addr(
                "aws_security_group_rule",
                &base_ident,
                &mut self.used_addrs,
            );
            let src_line = match src_sg_opt {
                Some(sg) => format!("source_security_group_id = {sg}.id"),
                None => "cidr_blocks              = [\"0.0.0.0/0\"]".to_string(),
            };
            let _ = writeln!(
                self.out,
                "resource \"aws_security_group_rule\" \"{rule_ident}\" {{\n  type                     = \"ingress\"\n  from_port                = {port}\n  to_port                  = {port}\n  protocol                 = \"tcp\"\n  security_group_id        = {dst_sg}.id\n  {src_line}\n  description              = \"{description}\"\n}}\n"
            );
            self.emitted_resources.push(rule_addr);
        }
    }

    fn ensure_node_sg(&mut self, node_id: &str, vpc_id: &str) -> String {
        if let Some(existing) = self.sg_cache.get(node_id) {
            return existing.clone();
        }
        if let Some(node) = self.nodes_by_id.get(node_id) {
            if let Some(sg_cid) = find_ancestor_sg(&node.parent, &self.page.topology.containers) {
                if let Some(addr) = self.tf_ref_by_element.get(sg_cid) {
                    self.sg_cache.insert(node_id.to_string(), addr.clone());
                    return addr.clone();
                }
            }
        }
        let vpc_addr = self
            .tf_ref_by_element
            .get(vpc_id)
            .cloned()
            .unwrap_or_else(|| format!("aws_vpc.{}", hcl_ident(vpc_id)));
        let label = self
            .nodes_by_id
            .get(node_id)
            .map(|n| n.label.as_str())
            .unwrap_or(node_id);
        let (sg_ident, sg_addr) = allocate_unique_tf_addr(
            "aws_security_group",
            &format!("sg_{}", hcl_ident(node_id)),
            &mut self.used_addrs,
        );
        let _ = writeln!(
            self.out,
            "resource \"aws_security_group\" \"{sg_ident}\" {{\n  name        = \"${{var.project_name}}-{sg_ident}\"\n  description = \"Least-privilege SG for {}\"\n  vpc_id      = {vpc_addr}.id\n  tags = {{\n    Name      = \"{} SG\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
            escape_hcl(label),
            escape_hcl(label)
        );
        self.emitted_resources.push(sg_addr.clone());
        self.sg_cache.insert(node_id.to_string(), sg_addr.clone());
        sg_addr
    }
}

fn find_ancestor_sg<'a>(
    parent: &'a Option<String>,
    containers: &'a [Container],
) -> Option<&'a str> {
    let mut cur = parent.as_deref();
    for _ in 0..16 {
        let id = cur?;
        let found = containers.iter().find(|c| c.id == id)?;
        if found.kind == ContainerKind::SecurityGroup {
            return Some(found.id.as_str());
        }
        cur = found.parent.as_deref();
    }
    None
}

fn classify_tier(tf_type: &str) -> Option<VpcTier> {
    match tf_type {
        "aws_lb" | "aws_apigatewayv2_api" => Some(VpcTier::LoadBalancer),
        "aws_ecs_cluster"
        | "aws_ecs_service"
        | "aws_ecs_task_definition"
        | "aws_eks_cluster"
        | "aws_lambda_function"
        | "aws_instance" => Some(VpcTier::Compute),
        "aws_db_instance"
        | "aws_rds_cluster"
        | "aws_neptune_cluster"
        | "aws_docdb_cluster"
        | "aws_redshift_cluster"
        | "aws_opensearch_domain" => Some(VpcTier::Database),
        "aws_elasticache_replication_group" => Some(VpcTier::Cache),
        _ => None,
    }
}

fn resolve_tier_rule(
    src_tier: Option<VpcTier>,
    dst_tier: VpcTier,
    server: &Node,
    server_type: &str,
    src_in_vpc: bool,
) -> Option<(u16, &'static str)> {
    let hay = format!(
        "{} {}",
        server.label.to_ascii_lowercase(),
        server
            .subtitle
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase()
    );
    match dst_tier {
        VpcTier::Database if src_in_vpc => {
            let port = match server_type {
                "aws_neptune_cluster" => 8182,
                "aws_docdb_cluster" => 27017,
                "aws_redshift_cluster" => 5439,
                "aws_opensearch_domain" => 443,
                _ if hay.contains("mysql") || hay.contains("mariadb") => 3306,
                _ => 5432,
            };
            Some((port, "Allow VPC tier access to database port"))
        }
        VpcTier::Cache if src_in_vpc => {
            let port = if hay.contains("memcached") {
                11211
            } else {
                6379
            };
            Some((port, "Allow VPC tier access to cache cluster"))
        }
        VpcTier::Compute if src_in_vpc => match src_tier {
            Some(VpcTier::LoadBalancer | VpcTier::Compute) | None => {
                Some((8080, "Allow VPC service-to-compute application traffic"))
            }
            _ => None,
        },
        VpcTier::LoadBalancer => Some((443, "Allow HTTPS ingress to load balancer")),
        _ => None,
    }
}
