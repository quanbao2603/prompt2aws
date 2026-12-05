//! Edge-driven Security Group & least-privilege IAM starter emitter (`security.tf`).
//!
//! Deduplicates against existing SG containers and IAM roles in `tf_ref_by_element`,
//! uses single-line `jsonencode({...})` (for `hcl_validate::scan_line_braces`), and
//! emits zero `*` wildcards or `0.0.0.0/0` DB/cache rules.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, Container, ContainerKind, EdgeDirection, EdgeRelation, Node};

use crate::hcl_emit::{escape_hcl, hcl_ident};
use crate::mapping::find_ancestor_vpc;
use crate::network_emit::allocate_unique_tf_addr;

/// Output produced by [`emit_security_and_iam`].
pub(crate) struct SecurityEmitOutput {
    pub(crate) security_tf: String,
    pub(crate) emitted_resources: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VpcTier {
    LoadBalancer,
    Compute,
    Database,
    Cache,
}

struct SecCtx<'a> {
    out: String,
    page: &'a ArchitecturePage,
    nodes_by_id: BTreeMap<&'a str, &'a Node>,
    node_tf_type: &'a BTreeMap<String, String>,
    tf_ref_by_element: &'a BTreeMap<String, String>,
    used_addrs: BTreeSet<String>,
    emitted_resources: Vec<String>,
    sg_cache: BTreeMap<String, String>,
}

/// Emits edge-driven VPC security groups/rules and least-privilege IAM roles/policies.
pub(crate) fn emit_security_and_iam(
    header: &str,
    page: &ArchitecturePage,
    node_tf_type: &BTreeMap<String, String>,
    existing_addrs: &BTreeSet<String>,
    tf_ref_by_element: &BTreeMap<String, String>,
) -> SecurityEmitOutput {
    let mut used_addrs = existing_addrs.clone();
    for addr in tf_ref_by_element.values() {
        used_addrs.insert(addr.clone());
    }
    let nodes_by_id = page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    let mut ctx = SecCtx {
        out: String::from(header),
        page,
        nodes_by_id,
        node_tf_type,
        tf_ref_by_element,
        used_addrs,
        emitted_resources: Vec::new(),
        sg_cache: BTreeMap::new(),
    };
    ctx.emit_security_groups();
    ctx.emit_iam_least_privilege();
    SecurityEmitOutput {
        security_tf: ctx.out,
        emitted_resources: ctx.emitted_resources,
    }
}

impl<'a> SecCtx<'a> {
    fn emit_security_groups(&mut self) {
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

    fn emit_iam_least_privilege(&mut self) {
        let mut grants_by_compute: BTreeMap<String, Vec<(String, &'static [&'static str])>> =
            BTreeMap::new();
        let mut existing_roles: BTreeMap<String, String> = BTreeMap::new();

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
            if compute_principal(from_tf).is_some() && to_tf == "aws_iam_role" {
                if let Some(addr) = self.tf_ref_by_element.get(&to_node.id) {
                    existing_roles.insert(from_node.id.clone(), addr.clone());
                }
                continue;
            }
            if compute_principal(to_tf).is_some() && from_tf == "aws_iam_role" {
                if let Some(addr) = self.tf_ref_by_element.get(&from_node.id) {
                    existing_roles.insert(to_node.id.clone(), addr.clone());
                }
                continue;
            }
            let pair = if compute_principal(from_tf).is_some()
                && managed_service_actions(to_tf, edge.relation).is_some()
            {
                Some((&from_node.id, &to_node.id, to_tf))
            } else if edge.direction == EdgeDirection::Bidirectional
                && compute_principal(to_tf).is_some()
                && managed_service_actions(from_tf, edge.relation).is_some()
            {
                Some((&to_node.id, &from_node.id, from_tf))
            } else {
                None
            };
            let Some((compute_id, target_id, target_tf)) = pair else {
                continue;
            };
            let (Some(actions), Some(target_addr)) = (
                managed_service_actions(target_tf, edge.relation),
                self.tf_ref_by_element.get(target_id),
            ) else {
                continue;
            };
            let list = grants_by_compute.entry(compute_id.clone()).or_default();
            if !list.iter().any(|(addr, _)| addr == target_addr) {
                list.push((target_addr.clone(), actions));
            }
        }

        for (compute_id, grants) in grants_by_compute {
            let Some(compute_node) = self.nodes_by_id.get(compute_id.as_str()) else {
                continue;
            };
            let principal = self
                .node_tf_type
                .get(&compute_id)
                .and_then(|t| compute_principal(t))
                .unwrap_or("ec2.amazonaws.com");
            let cident = hcl_ident(&compute_id);
            let role_addr = if let Some(existing) = existing_roles.get(&compute_id) {
                existing.clone()
            } else {
                let (role_ident, role_addr) = allocate_unique_tf_addr(
                    "aws_iam_role",
                    &format!("{cident}_exec_role"),
                    &mut self.used_addrs,
                );
                let _ = writeln!(
                    self.out,
                    "resource \"aws_iam_role\" \"{role_ident}\" {{\n  name               = \"${{var.project_name}}-{role_ident}\"\n  assume_role_policy = jsonencode({{ Version = \"2012-10-17\", Statement = [{{ Effect = \"Allow\", Action = \"sts:AssumeRole\", Principal = {{ Service = \"{principal}\" }} }}] }})\n  tags = {{\n    Name      = \"{} Execution Role\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                    escape_hcl(&compute_node.label)
                );
                self.emitted_resources.push(role_addr.clone());
                role_addr
            };
            let stmts: Vec<String> = grants
                .iter()
                .map(|(addr, acts)| {
                    let quoted: Vec<String> = acts.iter().map(|a| format!("\"{a}\"")).collect();
                    format!(
                        "{{ Effect = \"Allow\", Action = [{}], Resource = {addr}.arn }}",
                        quoted.join(", ")
                    )
                })
                .collect();
            let (pol_ident, pol_addr) = allocate_unique_tf_addr(
                "aws_iam_policy",
                &format!("{cident}_least_priv_policy"),
                &mut self.used_addrs,
            );
            let _ = writeln!(
                self.out,
                "resource \"aws_iam_policy\" \"{pol_ident}\" {{\n  name   = \"${{var.project_name}}-{pol_ident}\"\n  policy = jsonencode({{ Version = \"2012-10-17\", Statement = [{}] }})\n}}\n",
                stmts.join(", ")
            );
            self.emitted_resources.push(pol_addr.clone());
            let (att_ident, att_addr) = allocate_unique_tf_addr(
                "aws_iam_role_policy_attachment",
                &format!("{cident}_policy_attach"),
                &mut self.used_addrs,
            );
            let _ = writeln!(
                self.out,
                "resource \"aws_iam_role_policy_attachment\" \"{att_ident}\" {{\n  role       = {role_addr}.name\n  policy_arn = {pol_addr}.arn\n}}\n"
            );
            self.emitted_resources.push(att_addr);
        }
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

fn compute_principal(tf_type: &str) -> Option<&'static str> {
    match tf_type {
        "aws_lambda_function" => Some("lambda.amazonaws.com"),
        "aws_ecs_cluster" | "aws_ecs_service" | "aws_ecs_task_definition" => {
            Some("ecs-tasks.amazonaws.com")
        }
        "aws_eks_cluster" => Some("eks.amazonaws.com"),
        "aws_codebuild_project" => Some("codebuild.amazonaws.com"),
        "aws_instance" => Some("ec2.amazonaws.com"),
        _ => None,
    }
}

fn managed_service_actions(
    tf_type: &str,
    relation: Option<EdgeRelation>,
) -> Option<&'static [&'static str]> {
    let ro = matches!(relation, Some(EdgeRelation::DataRead));
    match tf_type {
        "aws_dynamodb_table" => Some(if ro {
            &["dynamodb:GetItem", "dynamodb:Query"]
        } else {
            &[
                "dynamodb:GetItem",
                "dynamodb:PutItem",
                "dynamodb:Query",
                "dynamodb:UpdateItem",
            ]
        }),
        "aws_s3_bucket" => Some(if ro {
            &["s3:GetObject", "s3:ListBucket"]
        } else {
            &["s3:GetObject", "s3:PutObject", "s3:ListBucket"]
        }),
        "aws_sqs_queue" => Some(&[
            "sqs:SendMessage",
            "sqs:ReceiveMessage",
            "sqs:DeleteMessage",
            "sqs:GetQueueAttributes",
        ]),
        "aws_sns_topic" => Some(&["sns:Publish"]),
        "aws_kms_key" => Some(&["kms:Decrypt", "kms:Encrypt", "kms:GenerateDataKey"]),
        "aws_secretsmanager_secret" => Some(&[
            "secretsmanager:GetSecretValue",
            "secretsmanager:DescribeSecret",
        ]),
        "aws_cloudwatch_event_bus" => Some(&["events:PutEvents"]),
        "aws_kinesis_stream" => Some(&[
            "kinesis:PutRecord",
            "kinesis:GetRecords",
            "kinesis:GetShardIterator",
        ]),
        "aws_kinesis_firehose_delivery_stream" => {
            Some(&["firehose:PutRecord", "firehose:PutRecordBatch"])
        }
        "aws_sfn_state_machine" => Some(&["states:StartExecution", "states:DescribeExecution"]),
        "aws_ecr_repository" => Some(&[
            "ecr:GetDownloadUrlForLayer",
            "ecr:BatchGetImage",
            "ecr:BatchCheckLayerAvailability",
        ]),
        "aws_cloudwatch_log_group" => Some(&["logs:CreateLogStream", "logs:PutLogEvents"]),
        "aws_athena_workgroup" => Some(&[
            "athena:StartQueryExecution",
            "athena:GetQueryExecution",
            "athena:GetQueryResults",
        ]),
        "aws_neptune_cluster" => Some(&[
            "neptune-db:ReadDataViaQuery",
            "neptune-db:WriteDataViaQuery",
        ]),
        "aws_opensearch_domain" => Some(&["es:ESHttpGet", "es:ESHttpPost", "es:ESHttpPut"]),
        "aws_appsync_graphql_api" => Some(&["appsync:GraphQL"]),
        "aws_ssm_parameter" => Some(&["ssm:GetParameter", "ssm:GetParameters"]),
        _ => None,
    }
}
