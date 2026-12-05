//! Deterministic offline AWS CloudFormation YAML emitter (`AWSTemplateFormatVersion: '2010-09-09'`).
//!
//! Produces `template.yaml` with `Parameters`, `Resources`, `Outputs`, and `DependsOn`,
//! using standard YAML `{ Ref: ... }` intrinsics so `import_cloudformation_template`
//! round-trips cleanly offline.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{ArchitectureDocument, ArchitecturePage, Container, ContainerKind, Node};
use serde_json::{json, Map, Value};

use crate::error::IacError;
use crate::mapping::{find_ancestor_vpc, NodeMappingResult};
use crate::network_emit::CidrAllocator;
use crate::IAC_GENERATOR_VERSION;

/// Emits a deterministic CloudFormation YAML `template.yaml` and mapped resource list.
pub(crate) fn emit_cloudformation_yaml(
    canonical: &ArchitectureDocument,
    page: &ArchitecturePage,
    topo_fp: &str,
    mapping: &NodeMappingResult,
) -> Result<(String, Vec<String>), IacError> {
    let mut used_ids = BTreeSet::new();
    let mut elem_to_logical: BTreeMap<String, String> = BTreeMap::new();
    let mut resources: Map<String, Value> = Map::new();
    let mut outputs: Map<String, Value> = Map::new();
    let mut mapped_resources = Vec::new();

    for c in &page.topology.containers {
        if matches!(
            c.kind,
            ContainerKind::Vpc
                | ContainerKind::PublicSubnet
                | ContainerKind::PrivateSubnet
                | ContainerKind::SecurityGroup
        ) {
            elem_to_logical.insert(c.id.clone(), cfn_logical_id("Res", &c.id, &mut used_ids));
        }
    }

    let mut cidr_alloc = CidrAllocator::new();
    for c in &page.topology.containers {
        let Some(lid) = elem_to_logical.get(&c.id).cloned() else {
            continue;
        };
        let vpc_lid = find_ancestor_vpc(&c.parent, &page.topology.containers)
            .and_then(|vid| elem_to_logical.get(vid))
            .cloned();
        match c.kind {
            ContainerKind::Vpc => {
                resources.insert(
                    lid.clone(),
                    json!({
                        "Type": "AWS::EC2::VPC",
                        "Properties": {
                            "CidrBlock": "10.0.0.0/16",
                            "EnableDnsSupport": true,
                            "EnableDnsHostnames": true,
                            "Tags": [{ "Key": "Name", "Value": c.label }, { "Key": "ManagedBy", "Value": "prompt2aws" }]
                        }
                    }),
                );
                outputs.insert(
                    format!("{lid}Id"),
                    json!({ "Description": format!("VPC ID for {}", c.label), "Value": { "Ref": lid } }),
                );
                mapped_resources.push(format!("AWS::EC2::VPC.{lid}"));
            }
            ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet => {
                let mut props = Map::new();
                if let Some(v) = vpc_lid {
                    props.insert("VpcId".to_string(), json!({ "Ref": v }));
                }
                props.insert(
                    "CidrBlock".to_string(),
                    json!(cidr_alloc.allocate_slash24()),
                );
                props.insert(
                    "MapPublicIpOnLaunch".to_string(),
                    json!(c.kind == ContainerKind::PublicSubnet),
                );
                props.insert(
                    "Tags".to_string(),
                    json!([{ "Key": "Name", "Value": c.label }, { "Key": "ManagedBy", "Value": "prompt2aws" }]),
                );
                resources.insert(
                    lid.clone(),
                    json!({ "Type": "AWS::EC2::Subnet", "Properties": props }),
                );
                mapped_resources.push(format!("AWS::EC2::Subnet.{lid}"));
            }
            ContainerKind::SecurityGroup => {
                let mut props = Map::new();
                props.insert(
                    "GroupDescription".to_string(),
                    json!(format!("Security group for {}", c.label)),
                );
                if let Some(v) = vpc_lid {
                    props.insert("VpcId".to_string(), json!({ "Ref": v }));
                }
                resources.insert(
                    lid.clone(),
                    json!({ "Type": "AWS::EC2::SecurityGroup", "Properties": props }),
                );
                mapped_resources.push(format!("AWS::EC2::SecurityGroup.{lid}"));
            }
            _ => {}
        }
    }

    for node in &page.topology.nodes {
        if mapping.node_tf_type.contains_key(&node.id) {
            elem_to_logical.insert(
                node.id.clone(),
                cfn_logical_id("Node", &node.id, &mut used_ids),
            );
        }
    }

    let mut deps_by_node: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for edge in &page.topology.edges {
        if edge.from != edge.to
            && mapping.node_tf_type.contains_key(&edge.from)
            && mapping.node_tf_type.contains_key(&edge.to)
        {
            if let Some(dst_lid) = elem_to_logical.get(&edge.to) {
                deps_by_node
                    .entry(edge.from.clone())
                    .or_default()
                    .insert(dst_lid.clone());
            }
        }
    }

    for node in &page.topology.nodes {
        let (Some(tf_type), Some(lid)) = (
            mapping.node_tf_type.get(&node.id),
            elem_to_logical.get(&node.id).cloned(),
        ) else {
            continue;
        };
        let cfn_type = tf_to_cfn_type(tf_type);
        let subnet_lid = find_ancestor_subnet(&node.parent, &page.topology.containers)
            .and_then(|sid| elem_to_logical.get(sid))
            .cloned();
        let vpc_lid = find_ancestor_vpc(&node.parent, &page.topology.containers)
            .and_then(|vid| elem_to_logical.get(vid))
            .cloned();
        let entry = build_node_resource(
            node,
            cfn_type,
            subnet_lid.as_deref(),
            vpc_lid.as_deref(),
            deps_by_node.get(&node.id),
        );
        resources.insert(lid.clone(), entry);
        mapped_resources.push(format!("{cfn_type}.{lid}"));
    }

    emit_cfn_security_starters(
        page,
        &mapping.node_tf_type,
        &elem_to_logical,
        &mut used_ids,
        &mut resources,
        &mut mapped_resources,
    );

    let default_region = canonical
        .meta
        .default_region
        .as_deref()
        .unwrap_or("us-east-1");
    let mut params = Map::new();
    params.insert(
        "ProjectName".to_string(),
        json!({ "Type": "String", "Default": canonical.meta.id }),
    );
    params.insert(
        "AwsRegion".to_string(),
        json!({ "Type": "String", "Default": default_region }),
    );

    let mut doc_map = Map::new();
    doc_map.insert(
        "AWSTemplateFormatVersion".to_string(),
        Value::String("2010-09-09".to_string()),
    );
    doc_map.insert(
        "Description".to_string(),
        Value::String(format!(
            "{} (generated by {IAC_GENERATOR_VERSION}, page '{}', fingerprint {topo_fp})",
            canonical.meta.title, page.id
        )),
    );
    doc_map.insert("Parameters".to_string(), Value::Object(params));
    doc_map.insert("Resources".to_string(), Value::Object(resources));
    if !outputs.is_empty() {
        doc_map.insert("Outputs".to_string(), Value::Object(outputs));
    }

    let yaml_body =
        serde_yaml_ng::to_string(&Value::Object(doc_map)).map_err(|e| IacError::Internal {
            message: format!("failed to serialize CloudFormation YAML: {e}"),
        })?;
    let header = format!(
        "# Generated by {IAC_GENERATOR_VERSION} (offline CloudFormation starter)\n\
         # Document: {} (revision {}, page '{}', topology {topo_fp})\n\
         # IMPORTANT: Review before deploying with CloudFormation.\n",
        canonical.meta.id, canonical.document_revision, page.id
    );
    Ok((format!("{header}{yaml_body}"), mapped_resources))
}

fn cfn_logical_id(prefix: &str, raw: &str, used: &mut BTreeSet<String>) -> String {
    let mut base = String::new();
    let mut upper_next = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            base.push(if upper_next {
                ch.to_ascii_uppercase()
            } else {
                ch
            });
            upper_next = false;
        } else {
            upper_next = true;
        }
    }
    if base.is_empty() || !base.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        base = format!("{prefix}{base}");
    }
    if used.insert(base.clone()) {
        return base;
    }
    let mut idx = 2usize;
    loop {
        let candidate = format!("{base}{idx}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        idx += 1;
    }
}

fn find_ancestor_subnet<'a>(
    parent: &'a Option<String>,
    containers: &'a [Container],
) -> Option<&'a str> {
    let mut cur = parent.as_deref();
    for _ in 0..16 {
        let id = cur?;
        let found = containers.iter().find(|c| c.id == id)?;
        if matches!(
            found.kind,
            ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet
        ) {
            return Some(found.id.as_str());
        }
        cur = found.parent.as_deref();
    }
    None
}

fn build_node_resource(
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
    match cfn_type {
        "AWS::RDS::DBInstance" => {
            props.insert("Engine".to_string(), json!("postgres"));
            props.insert("DBInstanceClass".to_string(), json!("db.t4g.medium"));
            props.insert("AllocatedStorage".to_string(), json!(20));
            props.insert("StorageEncrypted".to_string(), json!(true));
            props.insert("MultiAZ".to_string(), json!(true));
            props.insert("PubliclyAccessible".to_string(), json!(false));
        }
        "AWS::RDS::DBCluster" => {
            props.insert("Engine".to_string(), json!("aurora-postgresql"));
            props.insert("StorageEncrypted".to_string(), json!(true));
        }
        "AWS::DynamoDB::Table" => {
            props.insert("BillingMode".to_string(), json!("PAY_PER_REQUEST"));
            props.insert(
                "AttributeDefinitions".to_string(),
                json!([{ "AttributeName": "id", "AttributeType": "S" }]),
            );
            props.insert(
                "KeySchema".to_string(),
                json!([{ "AttributeName": "id", "KeyType": "HASH" }]),
            );
            props.insert(
                "SSESpecification".to_string(),
                json!({ "SSEEnabled": true }),
            );
        }
        "AWS::S3::Bucket" => {
            props.insert(
                "PublicAccessBlockConfiguration".to_string(),
                json!({ "BlockPublicAcls": true, "BlockPublicPolicy": true, "IgnorePublicAcls": true, "RestrictPublicBuckets": true }),
            );
            props.insert(
                "BucketEncryption".to_string(),
                json!({ "ServerSideEncryptionConfiguration": [{ "ServerSideEncryptionByDefault": { "SSEAlgorithm": "AES256" } }] }),
            );
        }
        "AWS::Lambda::Function" => {
            props.insert("Runtime".to_string(), json!("provided.al2023"));
            props.insert("Handler".to_string(), json!("bootstrap"));
        }
        "AWS::IAM::Role" => {
            props.insert(
                "AssumeRolePolicyDocument".to_string(),
                json!({ "Version": "2012-10-17", "Statement": [{ "Effect": "Allow", "Principal": { "Service": "ec2.amazonaws.com" }, "Action": "sts:AssumeRole" }] }),
            );
        }
        "AWS::Logs::LogGroup" => {
            props.insert("RetentionInDays".to_string(), json!(30));
        }
        _ => {
            props.insert("Name".to_string(), json!(node.label));
        }
    }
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

fn emit_cfn_security_starters(
    page: &ArchitecturePage,
    node_tf_type: &BTreeMap<String, String>,
    elem_to_logical: &BTreeMap<String, String>,
    used_ids: &mut BTreeSet<String>,
    resources: &mut Map<String, Value>,
    mapped_resources: &mut Vec<String>,
) {
    for edge in &page.topology.edges {
        let (Some(from_tf), Some(to_tf)) = (
            node_tf_type.get(&edge.from).map(String::as_str),
            node_tf_type.get(&edge.to).map(String::as_str),
        ) else {
            continue;
        };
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
            let Some(dst_lid) = elem_to_logical.get(&edge.to) else {
                continue;
            };
            let actions = match to_tf {
                "aws_dynamodb_table" => json!([
                    "dynamodb:GetItem",
                    "dynamodb:PutItem",
                    "dynamodb:Query",
                    "dynamodb:UpdateItem"
                ]),
                "aws_s3_bucket" => json!(["s3:GetObject", "s3:PutObject", "s3:ListBucket"]),
                "aws_sqs_queue" => {
                    json!(["sqs:SendMessage", "sqs:ReceiveMessage", "sqs:DeleteMessage"])
                }
                _ => json!(["sns:Publish"]),
            };
            let pol_lid = cfn_logical_id("Policy", &format!("{}_{}", edge.from, edge.to), used_ids);
            resources.insert(
                pol_lid.clone(),
                json!({
                    "Type": "AWS::IAM::Policy",
                    "DependsOn": dst_lid,
                    "Properties": {
                        "PolicyName": pol_lid,
                        "PolicyDocument": {
                            "Version": "2012-10-17",
                            "Statement": [{ "Effect": "Allow", "Action": actions, "Resource": { "Fn::GetAtt": [dst_lid, "Arn"] } }]
                        }
                    }
                }),
            );
            mapped_resources.push(format!("AWS::IAM::Policy.{pol_lid}"));
        }
    }
}

fn tf_to_cfn_type(tf_type: &str) -> &'static str {
    match tf_type {
        "aws_instance" => "AWS::EC2::Instance",
        "aws_lb" => "AWS::ElasticLoadBalancingV2::LoadBalancer",
        "aws_db_instance" => "AWS::RDS::DBInstance",
        "aws_rds_cluster" => "AWS::RDS::DBCluster",
        "aws_dynamodb_table" => "AWS::DynamoDB::Table",
        "aws_s3_bucket" => "AWS::S3::Bucket",
        "aws_lambda_function" => "AWS::Lambda::Function",
        "aws_ecs_cluster" => "AWS::ECS::Cluster",
        "aws_ecs_service" | "aws_ecs_task_definition" => "AWS::ECS::Service",
        "aws_sqs_queue" => "AWS::SQS::Queue",
        "aws_sns_topic" => "AWS::SNS::Topic",
        "aws_cloudfront_distribution" => "AWS::CloudFront::Distribution",
        "aws_apigatewayv2_api" => "AWS::ApiGatewayV2::Api",
        "aws_iam_role" => "AWS::IAM::Role",
        "aws_cloudwatch_log_group" => "AWS::Logs::LogGroup",
        "aws_elasticache_replication_group" => "AWS::ElastiCache::ReplicationGroup",
        "aws_ecr_repository" => "AWS::ECR::Repository",
        "aws_eks_cluster" => "AWS::EKS::Cluster",
        "aws_kms_key" => "AWS::KMS::Key",
        "aws_secretsmanager_secret" => "AWS::SecretsManager::Secret",
        "aws_cloudwatch_event_bus" => "AWS::Events::EventBus",
        "aws_sfn_state_machine" => "AWS::StepFunctions::StateMachine",
        "aws_wafv2_web_acl" => "AWS::WAFv2::WebACL",
        "aws_cognito_user_pool" => "AWS::Cognito::UserPool",
        "aws_appsync_graphql_api" => "AWS::AppSync::GraphQLApi",
        "aws_opensearch_domain" => "AWS::OpenSearchService::Domain",
        "aws_neptune_cluster" => "AWS::Neptune::DBCluster",
        "aws_redshift_cluster" => "AWS::Redshift::Cluster",
        "aws_internet_gateway" => "AWS::EC2::InternetGateway",
        "aws_nat_gateway" => "AWS::EC2::NatGateway",
        "aws_route53_zone" => "AWS::Route53::HostedZone",
        "aws_cloudtrail" => "AWS::CloudTrail::Trail",
        "aws_msk_cluster" => "AWS::MSK::Cluster",
        "aws_backup_vault" => "AWS::Backup::BackupVault",
        "aws_batch_compute_environment" => "AWS::Batch::ComputeEnvironment",
        "aws_ssm_parameter" => "AWS::SSM::Parameter",
        "aws_cloudwatch_metric_alarm" => "AWS::CloudWatch::Alarm",
        "aws_codebuild_project" => "AWS::CodeBuild::Project",
        "aws_amplify_app" => "AWS::Amplify::App",
        "aws_config_configuration_recorder" => "AWS::Config::ConfigurationRecorder",
        "aws_athena_workgroup" => "AWS::Athena::WorkGroup",
        "aws_kinesis_stream" => "AWS::Kinesis::Stream",
        "aws_efs_file_system" => "AWS::EFS::FileSystem",
        "aws_glue_catalog_database" => "AWS::Glue::Database",
        "aws_docdb_cluster" => "AWS::DocDB::DBCluster",
        "aws_vpc_endpoint" => "AWS::EC2::VPCEndpoint",
        _ => "AWS::CloudFormation::CustomResource",
    }
}
