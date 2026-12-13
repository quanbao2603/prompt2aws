use p2a_schema::model::{ContainerKind, NodeKind};

/// Maps a Terraform `aws_*` resource type to either a container kind or a `(slug, entry_id, category, NodeKind)`.
pub(crate) enum TfMapping {
    Container(ContainerKind),
    Node {
        slug: &'static str,
        entry_id: &'static str,
        category: &'static str,
        kind: NodeKind,
    },
}

const TF_NODE_MAPPINGS: &[(&str, &str, &str, &str, NodeKind)] = &[
    (
        "aws_instance",
        "amazon-ec2",
        "service:compute:amazon-ec2",
        "compute",
        NodeKind::Service,
    ),
    (
        "aws_lb",
        "elastic-load-balancing",
        "service:networking-content-delivery:elastic-load-balancing",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "aws_alb",
        "elastic-load-balancing",
        "service:networking-content-delivery:elastic-load-balancing",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "aws_lb_target_group",
        "elastic-load-balancing",
        "service:networking-content-delivery:elastic-load-balancing",
        "networking-content-delivery",
        NodeKind::Resource,
    ),
    (
        "aws_db_instance",
        "amazon-rds",
        "service:databases:amazon-rds",
        "databases",
        NodeKind::Database,
    ),
    (
        "aws_dynamodb_table",
        "amazon-dynamodb",
        "service:databases:amazon-dynamodb",
        "databases",
        NodeKind::Database,
    ),
    (
        "aws_s3_bucket",
        "amazon-simple-storage-service",
        "service:storage:amazon-simple-storage-service",
        "storage",
        NodeKind::Service,
    ),
    (
        "aws_lambda_function",
        "aws-lambda",
        "service:compute:aws-lambda",
        "compute",
        NodeKind::Service,
    ),
    (
        "aws_ecs_cluster",
        "amazon-elastic-container-service",
        "service:containers:amazon-elastic-container-service",
        "containers",
        NodeKind::Service,
    ),
    (
        "aws_ecs_service",
        "amazon-elastic-container-service",
        "service:containers:amazon-elastic-container-service",
        "containers",
        NodeKind::Service,
    ),
    (
        "aws_sqs_queue",
        "amazon-simple-queue-service",
        "service:application-integration:amazon-simple-queue-service",
        "application-integration",
        NodeKind::Queue,
    ),
    (
        "aws_sns_topic",
        "amazon-simple-notification-service",
        "service:application-integration:amazon-simple-notification-service",
        "application-integration",
        NodeKind::Queue,
    ),
    (
        "aws_cloudfront_distribution",
        "amazon-cloudfront",
        "service:networking-content-delivery:amazon-cloudfront",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "aws_iam_role",
        "aws-identity-and-access-management",
        "service:security-identity:aws-identity-and-access-management",
        "security-identity",
        NodeKind::Service,
    ),
    (
        "aws_iam_policy",
        "aws-identity-and-access-management",
        "service:security-identity:aws-identity-and-access-management",
        "security-identity",
        NodeKind::Service,
    ),
    (
        "aws_apigatewayv2_api",
        "amazon-api-gateway",
        "service:networking-content-delivery:amazon-api-gateway",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "aws_elasticache_replication_group",
        "amazon-elasticache",
        "service:databases:amazon-elasticache",
        "databases",
        NodeKind::Database,
    ),
    (
        "aws_cloudwatch_log_group",
        "amazon-cloudwatch",
        "service:management-tools:amazon-cloudwatch",
        "management-tools",
        NodeKind::Service,
    ),
    (
        "aws_cloudwatch_metric_alarm",
        "amazon-cloudwatch",
        "service:management-tools:amazon-cloudwatch",
        "management-tools",
        NodeKind::Service,
    ),
    (
        "aws_cloudwatch_event_bus",
        "amazon-eventbridge",
        "service:application-integration:amazon-eventbridge",
        "application-integration",
        NodeKind::Service,
    ),
    (
        "aws_cloudwatch_event_rule",
        "amazon-eventbridge",
        "service:application-integration:amazon-eventbridge",
        "application-integration",
        NodeKind::Service,
    ),
    (
        "aws_ssm_parameter",
        "aws-systems-manager",
        "service:management-tools:aws-systems-manager",
        "management-tools",
        NodeKind::Service,
    ),
    (
        "aws_eks_cluster",
        "amazon-elastic-kubernetes-service",
        "service:containers:amazon-elastic-kubernetes-service",
        "containers",
        NodeKind::Service,
    ),
    (
        "aws_wafv2_web_acl",
        "aws-waf",
        "service:security-identity:aws-waf",
        "security-identity",
        NodeKind::Service,
    ),
    (
        "aws_cognito_user_pool",
        "amazon-cognito",
        "service:security-identity:amazon-cognito",
        "security-identity",
        NodeKind::Service,
    ),
    (
        "aws_bedrock_custom_model",
        "amazon-bedrock",
        "service:artificial-intelligence:amazon-bedrock",
        "artificial-intelligence",
        NodeKind::Service,
    ),
    (
        "aws_bedrock_inference_profile",
        "amazon-bedrock",
        "service:artificial-intelligence:amazon-bedrock",
        "artificial-intelligence",
        NodeKind::Service,
    ),
    (
        "aws_bedrock_guardrail",
        "amazon-bedrock",
        "service:artificial-intelligence:amazon-bedrock",
        "artificial-intelligence",
        NodeKind::Service,
    ),
];

pub(crate) fn map_terraform_resource_type(tf_type: &str, body_hint: &str) -> Option<TfMapping> {
    match tf_type {
        "aws_vpc" => Some(TfMapping::Container(ContainerKind::Vpc)),
        "aws_subnet" => Some(TfMapping::Container(
            if body_hint.contains("map_public_ip_on_launch = true")
                || body_hint.to_ascii_lowercase().contains("public")
            {
                ContainerKind::PublicSubnet
            } else {
                ContainerKind::PrivateSubnet
            },
        )),
        "aws_security_group" => Some(TfMapping::Container(ContainerKind::SecurityGroup)),
        other => TF_NODE_MAPPINGS.iter().find(|(t, ..)| *t == other).map(
            |(_, slug, entry_id, category, kind)| TfMapping::Node {
                slug,
                entry_id,
                category,
                kind: kind.clone(),
            },
        ),
    }
}
