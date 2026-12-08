use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, Node};

use super::constructs::{pascal_ident, sanitize_ts_string, unique_ts_var};
use crate::mapping::find_ancestor_vpc;

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_cdk_edge_wiring(
    body: &mut String,
    page: &ArchitecturePage,
    node_tf_type: &BTreeMap<String, String>,
    vpc_var_by_id: &BTreeMap<String, String>,
    node_var_by_id: &BTreeMap<String, String>,
    sg_var_by_node: &mut BTreeMap<String, String>,
    used_vars: &mut BTreeSet<String>,
    imports: &mut BTreeSet<&'static str>,
    mapped_resources: &mut Vec<String>,
) {
    let nodes_by_id: BTreeMap<&str, &Node> = page
        .topology
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    for edge in &page.topology.edges {
        let (Some(&from_node), Some(&to_node)) = (
            nodes_by_id.get(edge.from.as_str()),
            nodes_by_id.get(edge.to.as_str()),
        ) else {
            continue;
        };
        let (Some(from_tf), Some(to_tf)) = (
            node_tf_type.get(&from_node.id).map(String::as_str),
            node_tf_type.get(&to_node.id).map(String::as_str),
        ) else {
            continue;
        };

        if let (Some(src_vpc), Some(dst_vpc)) = (
            find_ancestor_vpc(&from_node.parent, &page.topology.containers)
                .and_then(|v| vpc_var_by_id.get(v)),
            find_ancestor_vpc(&to_node.parent, &page.topology.containers)
                .and_then(|v| vpc_var_by_id.get(v)),
        ) {
            let port = match to_tf {
                "aws_db_instance" | "aws_rds_cluster" => Some(5432),
                "aws_elasticache_replication_group" => Some(6379),
                "aws_ecs_cluster"
                | "aws_ecs_service"
                | "aws_ecs_task_definition"
                | "aws_instance" => Some(8080),
                _ => None,
            };
            if let Some(p) = port {
                imports.insert("aws_ec2 as ec2");
                let src_sg = ensure_cdk_sg(
                    body,
                    &from_node.id,
                    src_vpc,
                    sg_var_by_node,
                    used_vars,
                    mapped_resources,
                );
                let dst_sg = ensure_cdk_sg(
                    body,
                    &to_node.id,
                    dst_vpc,
                    sg_var_by_node,
                    used_vars,
                    mapped_resources,
                );
                let _ = writeln!(body, "    {dst_sg}.addIngressRule({src_sg}, ec2.Port.tcp({p}), 'Allow tier traffic from {}');", sanitize_ts_string(&from_node.id));
            }
        }

        if matches!(
            from_tf,
            "aws_lambda_function"
                | "aws_ecs_cluster"
                | "aws_ecs_service"
                | "aws_ecs_task_definition"
                | "aws_instance"
        ) && matches!(
            to_tf,
            "aws_dynamodb_table" | "aws_s3_bucket" | "aws_sqs_queue" | "aws_sns_topic"
        ) {
            if let (Some(src_var), Some(dst_var)) = (
                node_var_by_id.get(&from_node.id),
                node_var_by_id.get(&to_node.id),
            ) {
                imports.insert("aws_iam as iam");
                let (actions, arn_expr) = match to_tf {
                    "aws_dynamodb_table" => ("['dynamodb:GetItem', 'dynamodb:PutItem', 'dynamodb:Query', 'dynamodb:UpdateItem']", format!("{dst_var}.tableArn")),
                    "aws_s3_bucket" => ("['s3:GetObject', 's3:PutObject', 's3:ListBucket']", format!("{dst_var}.bucketArn")),
                    "aws_sqs_queue" => ("['sqs:SendMessage', 'sqs:ReceiveMessage', 'sqs:DeleteMessage']", format!("{dst_var}.queueArn")),
                    _ => ("['sns:Publish']", format!("{dst_var}.topicArn")),
                };
                if from_tf == "aws_lambda_function" {
                    let _ = writeln!(body, "    {src_var}.addToRolePolicy(new iam.PolicyStatement({{ effect: iam.Effect.ALLOW, actions: {actions}, resources: [{arn_expr}] }}));");
                } else {
                    let role_var = unique_ts_var(
                        "role",
                        &format!("{}_{}", from_node.id, to_node.id),
                        used_vars,
                    );
                    let role_lid =
                        pascal_ident(&format!("{}_{}_Role", from_node.id, to_node.id), "Role");
                    let principal = if from_tf == "aws_instance" {
                        "ec2.amazonaws.com"
                    } else {
                        "ecs-tasks.amazonaws.com"
                    };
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
