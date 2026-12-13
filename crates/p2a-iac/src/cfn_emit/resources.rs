use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{ArchitecturePage, Node};
use serde_json::{json, Map, Value};

use super::cfn_logical_id;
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

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_cfn_security_starters(
    page: &ArchitecturePage,
    node_tf_type: &BTreeMap<String, String>,
    bedrock_targets: &BTreeSet<String>,
    elem_to_logical: &BTreeMap<String, String>,
    used_ids: &mut BTreeSet<String>,
    resources: &mut Map<String, Value>,
    mapped_resources: &mut Vec<String>,
    warnings: &mut Vec<IacWarning>,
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
        let from_tf = node_tf_type.get(&edge.from).map(String::as_str);
        let to_tf = node_tf_type.get(&edge.to).map(String::as_str);

        if from_tf == Some("aws_cloudwatch_event_rule") && to_tf == Some("aws_lambda_function") {
            let Some(lambda_lid) = elem_to_logical.get(&edge.to) else {
                continue;
            };
            let perm_lid = cfn_logical_id(
                "LambdaPerm",
                &format!("{}_{}", edge.from, edge.to),
                used_ids,
            );
            let mut props = Map::new();
            props.insert("Action".to_string(), json!("lambda:InvokeFunction"));
            props.insert(
                "FunctionName".to_string(),
                json!({ "Fn::GetAtt": [lambda_lid, "Arn"] }),
            );
            props.insert("Principal".to_string(), json!("events.amazonaws.com"));
            if let Some(rule_lid) = elem_to_logical.get(&edge.from) {
                props.insert(
                    "SourceArn".to_string(),
                    json!({ "Fn::GetAtt": [rule_lid, "Arn"] }),
                );
            } else {
                warnings.push(IacWarning {
                    code: "IAC_IAM_EVIDENCE_INCOMPLETE".to_string(),
                    element_id: to_node.id.clone(),
                    message: format!(
                        "CFN AWS::Lambda::Permission '{}' omitted SourceArn because rule '{}' is unmapped",
                        perm_lid, from_node.id
                    ),
                });
            }
            resources.insert(
                perm_lid.clone(),
                json!({ "Type": "AWS::Lambda::Permission", "Properties": props }),
            );
            mapped_resources.push(format!("AWS::Lambda::Permission.{perm_lid}"));
            continue;
        }

        if from_tf == Some("aws_lambda_function") && bedrock_targets.contains(&to_node.id) {
            if let Some(spec) = resolve_bedrock_grant(edge, to_node, None, warnings) {
                let pol_lid =
                    cfn_logical_id("Policy", &format!("{}_{}", edge.from, edge.to), used_ids);
                let resource_val = if spec.resources.len() == 1 {
                    Value::String(spec.resources[0].clone())
                } else {
                    Value::Array(spec.resources.into_iter().map(Value::String).collect())
                };
                resources.insert(
                    pol_lid.clone(),
                    json!({
                        "Type": "AWS::IAM::Policy",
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
                mapped_resources.push(format!("AWS::IAM::Policy.{pol_lid}"));
            }
            continue;
        }

        let (Some(ft), Some(tt)) = (from_tf, to_tf) else {
            continue;
        };
        if !matches!(
            ft,
            "aws_lambda_function"
                | "aws_ecs_cluster"
                | "aws_ecs_service"
                | "aws_ecs_task_definition"
                | "aws_instance"
        ) {
            continue;
        }
        if matches!(
            tt,
            "aws_dynamodb_table"
                | "aws_s3_bucket"
                | "aws_sqs_queue"
                | "aws_sns_topic"
                | "aws_cloudwatch_log_group"
                | "aws_ssm_parameter"
        ) {
            let resource_expr = match elem_to_logical.get(&edge.to) {
                Some(dst_lid) if tt == "aws_ssm_parameter" => {
                    json!({ "Fn::Sub": ["arn:${AWS::Partition}:ssm:${AWS::Region}:${AWS::AccountId}:parameter${Name}", { "Name": { "Ref": dst_lid } }] })
                }
                Some(dst_lid) => json!({ "Fn::GetAtt": [dst_lid, "Arn"] }),
                None if tt == "aws_ssm_parameter"
                    && resolve_ssm_param_type(to_node) == SsmParamType::SecureString =>
                {
                    json!("<attach-ssm-securestring-parameter-arn>")
                }
                None => continue,
            };
            let actions = match tt {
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
                "aws_sns_topic" => json!(["sns:Publish"]),
                "aws_cloudwatch_log_group" => json!(["logs:CreateLogStream", "logs:PutLogEvents"]),
                _ => json!(["ssm:GetParameter", "ssm:GetParameters"]),
            };
            let pol_lid = cfn_logical_id("Policy", &format!("{}_{}", edge.from, edge.to), used_ids);
            let mut pol_obj = Map::new();
            pol_obj.insert("Type".to_string(), json!("AWS::IAM::Policy"));
            if let Some(dst_lid) = elem_to_logical.get(&edge.to) {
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
            resources.insert(pol_lid.clone(), Value::Object(pol_obj));
            mapped_resources.push(format!("AWS::IAM::Policy.{pol_lid}"));
        }
    }
}

pub(super) fn tf_to_cfn_type(tf_type: &str) -> &'static str {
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
        "aws_cloudwatch_event_rule" => "AWS::Events::Rule",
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
        "aws_lambda_permission" => "AWS::Lambda::Permission",
        "aws_codebuild_project" => "AWS::CodeBuild::Project",
        "aws_amplify_app" => "AWS::Amplify::App",
        "aws_config_configuration_recorder" => "AWS::Config::ConfigurationRecorder",
        "aws_athena_workgroup" => "AWS::Athena::WorkGroup",
        "aws_kinesis_stream" => "AWS::Kinesis::Stream",
        "aws_efs_file_system" => "AWS::EFS::FileSystem",
        "aws_glue_catalog_database" => "AWS::Glue::Database",
        "aws_docdb_cluster" => "AWS::DocDB::DBCluster",
        "aws_vpc_endpoint" => "AWS::EC2::VPCEndpoint",
        "aws_bedrock_guardrail" => "AWS::Bedrock::Guardrail",
        _ => "AWS::CloudFormation::CustomResource",
    }
}
