//! AWS resource classifiers and policy/metadata extraction helpers.

use p2a_schema::{Node, NodeKind};

pub(crate) use super::az_classifier::resolved_node_az_count;

/// Valid AWS CloudWatch Logs `retention_in_days` values (`PutRetentionPolicy`).
pub(crate) const VALID_LOG_RETENTION_DAYS: [u64; 22] = [
    1, 3, 5, 7, 14, 30, 60, 90, 120, 150, 180, 365, 400, 545, 731, 1096, 1827, 2192, 2557, 2922,
    3288, 3653,
];

pub(crate) fn is_valid_log_retention_days(days: u64) -> bool {
    VALID_LOG_RETENTION_DAYS.contains(&days)
}

pub(crate) fn node_slug(node: &Node) -> String {
    node.catalog_ref
        .as_ref()
        .map(|c| c.slug.to_ascii_lowercase())
        .unwrap_or_else(|| node.label.to_ascii_lowercase())
}

pub(crate) fn node_iac_type(node: &Node) -> Option<&str> {
    node.iac.as_ref().and_then(|s| s.resource_type.as_deref())
}

pub(crate) fn is_s3(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("simple-storage-service") || s == "s3" || s.contains("s3-bucket")
}

pub(crate) fn is_iam(node: &Node) -> bool {
    let s = node_slug(node);
    if matches!(
        node_iac_type(node),
        Some(
            "aws_iam_role"
                | "aws_iam_policy"
                | "aws_iam_role_policy"
                | "AWS::IAM::Role"
                | "AWS::IAM::Policy"
        )
    ) {
        return true;
    }
    s.contains("identity-and-access-management") || s == "iam" || s.contains("iam-role")
}

pub(crate) fn is_rds_or_db(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("rds")
        || s.contains("aurora")
        || s.contains("dynamodb")
        || s.contains("elasticache")
        || s.contains("redshift")
        || matches!(node.kind, NodeKind::Database)
}

pub(crate) fn is_relational_db(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("rds") || s.contains("aurora")
}

pub(crate) fn is_stateful_storage_or_db(node: &Node) -> bool {
    let s = node_slug(node);
    is_rds_or_db(node) || is_s3(node) || s.contains("efs") || s.contains("sqs")
}

pub(crate) fn is_public_entry(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("load-balancing")
        || s.contains("alb")
        || s.contains("api-gateway")
        || s.contains("cloudfront")
}

pub(crate) fn is_nat(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("nat-gateway") || s.contains("nat_gateway")
}

pub(crate) fn is_compute_node(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("ec2") || s.contains("elastic-container-service") || s.contains("ecs")
}

pub(crate) fn is_logging_node(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("cloudwatch") || s.contains("cloudtrail") || s.contains("opensearch")
}

pub(crate) fn is_cache_or_queue(node: &Node) -> bool {
    let s = node_slug(node);
    s.contains("elasticache")
        || s.contains("cloudfront")
        || s.contains("sqs")
        || s.contains("eventbridge")
        || s.contains("sns")
}

pub(crate) fn is_lambda(node: &Node) -> bool {
    if let Some(rt) = node_iac_type(node) {
        if matches!(rt, "aws_lambda_function" | "AWS::Lambda::Function") {
            return true;
        }
        if matches!(rt, "aws_lambda_permission" | "AWS::Lambda::Permission") {
            return false;
        }
    }
    let s = node_slug(node);
    s.contains("lambda") && !s.contains("permission")
}

pub(crate) fn is_eventbridge(node: &Node) -> bool {
    if let Some(rt) = node_iac_type(node) {
        if matches!(
            rt,
            "aws_cloudwatch_event_rule"
                | "aws_cloudwatch_event_target"
                | "aws_cloudwatch_event_bus"
                | "aws_scheduler_schedule"
                | "AWS::Events::Rule"
                | "AWS::Events::EventBus"
                | "AWS::Scheduler::Schedule"
        ) {
            return true;
        }
    }
    let s = node_slug(node);
    s.contains("eventbridge") || s.contains("cloudwatch-event") || s.contains("event-rule")
}

pub(crate) fn is_eventbridge_bare_bus(node: &Node, has_outbound_edges: bool) -> bool {
    let is_bus_iac = matches!(
        node_iac_type(node),
        Some("aws_cloudwatch_event_bus" | "AWS::Events::EventBus")
    );
    let has_rule_evidence = node.metadata.contains_key("targets")
        || node.metadata.contains_key("target_id")
        || node.metadata.contains_key("target_arn")
        || node.metadata.contains_key("event_pattern")
        || node.metadata.contains_key("schedule_expression")
        || has_outbound_edges;
    is_bus_iac && !has_rule_evidence
}

pub(crate) fn is_metric_alarm(node: &Node) -> bool {
    if let Some(rt) = node_iac_type(node) {
        if matches!(rt, "aws_cloudwatch_metric_alarm" | "AWS::CloudWatch::Alarm") {
            return true;
        }
    }
    let s = node_slug(node);
    let lbl = node.label.to_ascii_lowercase();
    s.contains("alarm") || lbl.contains("alarm")
}

pub(crate) fn is_log_group(node: &Node) -> bool {
    if is_metric_alarm(node) {
        return false;
    }
    if let Some(rt) = node_iac_type(node) {
        return matches!(rt, "aws_cloudwatch_log_group" | "AWS::Logs::LogGroup");
    }
    let s = node_slug(node);
    let lbl = node.label.to_ascii_lowercase();
    let sub = node
        .subtitle
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if s.contains("log-group") || s.contains("log_group") || s.contains("cloudwatch-logs") {
        return true;
    }
    let has_log_meta = node.metadata.contains_key("log_group_name")
        || node.metadata.contains_key("retention_in_days")
        || node.metadata.contains_key("retention_days")
        || node.metadata.contains_key("RetentionInDays");
    (s.contains("cloudwatch") || lbl.contains("log group") || sub.contains("log group"))
        && (has_log_meta || lbl.contains("log") || sub.contains("log"))
}

pub(crate) fn is_ssm_parameter(node: &Node) -> bool {
    if let Some(rt) = node_iac_type(node) {
        return matches!(rt, "aws_ssm_parameter" | "AWS::SSM::Parameter");
    }
    let s = node_slug(node);
    let lbl = node.label.to_ascii_lowercase();
    let has_ssm_meta = node.metadata.contains_key("parameter_type")
        || node.metadata.contains_key("ssm_type")
        || node.metadata.contains_key("parameter_name");
    s.contains("ssm-parameter")
        || s.contains("ssm_parameter")
        || s.contains("parameter-store")
        || s.contains("parameter_store")
        || ((s.contains("systems-manager") || s == "ssm" || s == "aws-ssm")
            && (has_ssm_meta || lbl.contains("parameter") || lbl.contains("ssm")))
}

pub(crate) fn is_sqs(node: &Node) -> bool {
    if matches!(
        node_iac_type(node),
        Some("aws_sqs_queue" | "AWS::SQS::Queue")
    ) {
        return true;
    }
    let s = node_slug(node);
    s.contains("simple-queue-service") || s == "sqs" || s.contains("sqs-queue")
}

pub(crate) fn is_sns(node: &Node) -> bool {
    if matches!(
        node_iac_type(node),
        Some("aws_sns_topic" | "AWS::SNS::Topic")
    ) {
        return true;
    }
    let s = node_slug(node);
    s.contains("simple-notification-service") || s == "sns" || s.contains("sns-topic")
}

pub(crate) fn is_sync_caller(node: &Node) -> bool {
    let s = node_slug(node);
    is_public_entry(node) || s.contains("appsync")
}

pub(crate) fn is_async_trigger_source(node: &Node) -> bool {
    is_eventbridge(node) || is_sns(node) || is_s3(node)
}

pub(crate) fn is_stream_or_queue_source(node: &Node) -> bool {
    let s = node_slug(node);
    is_sqs(node) || s.contains("kinesis") || s.contains("dynamodb") || s.contains("msk")
}

pub(crate) fn is_compute_caller(node: &Node) -> bool {
    is_lambda(node) || is_compute_node(node) || node_slug(node).contains("fargate")
}

pub(crate) fn is_bedrock_guardrail_node(node: &Node) -> bool {
    if matches!(
        node_iac_type(node),
        Some("aws_bedrock_guardrail" | "AWS::Bedrock::Guardrail")
    ) {
        return true;
    }
    let s = node_slug(node);
    let lbl = node.label.to_ascii_lowercase();
    s.contains("bedrock-guardrail")
        || s.contains("bedrock_guardrail")
        || ((s.contains("guardrail") || lbl.contains("bedrock guardrail"))
            && !s.contains("amazon-bedrock"))
}

pub(crate) fn is_bedrock_node(node: &Node) -> bool {
    if is_bedrock_guardrail_node(node) {
        return false;
    }
    if matches!(
        node_iac_type(node),
        Some(
            "aws_bedrock_custom_model"
                | "aws_bedrock_inference_profile"
                | "aws_bedrock_agent_agent"
                | "aws_bedrock_knowledge_base"
                | "aws_bedrockagent_agent"
                | "aws_bedrockagent_knowledge_base"
                | "AWS::Bedrock::Agent"
                | "AWS::Bedrock::KnowledgeBase"
                | "AWS::Bedrock::ApplicationInferenceProfile"
        )
    ) {
        return true;
    }
    let s = node_slug(node);
    s == "bedrock"
        || s.contains("amazon-bedrock")
        || (s.contains("bedrock") && !s.contains("guardrail"))
}

pub(crate) fn is_apigw_authorizer_node(node: &Node) -> bool {
    if matches!(
        node_iac_type(node),
        Some(
            "aws_apigatewayv2_authorizer"
                | "aws_api_gateway_authorizer"
                | "AWS::ApiGatewayV2::Authorizer"
                | "AWS::ApiGateway::Authorizer"
        )
    ) {
        return true;
    }
    node_slug(node).contains("authorizer")
}

pub(crate) fn is_apigw_node(node: &Node) -> bool {
    if is_apigw_authorizer_node(node) {
        return false;
    }
    if matches!(
        node_iac_type(node),
        Some(
            "aws_apigatewayv2_api"
                | "aws_api_gateway_rest_api"
                | "aws_apigatewayv2_stage"
                | "aws_api_gateway_stage"
                | "AWS::ApiGatewayV2::Api"
                | "AWS::ApiGateway::RestApi"
        )
    ) {
        return true;
    }
    let s = node_slug(node);
    s.contains("api-gateway")
        || s.contains("api_gateway")
        || s == "apigw"
        || s.contains("apigateway")
}

pub(crate) fn is_cloudfront_oac_node(node: &Node) -> bool {
    if matches!(
        node_iac_type(node),
        Some("aws_cloudfront_origin_access_control" | "AWS::CloudFront::OriginAccessControl")
    ) {
        return true;
    }
    let s = node_slug(node);
    s.contains("origin-access-control") || s.contains("origin_access_control") || s == "oac"
}

pub(crate) fn is_cloudfront_node(node: &Node) -> bool {
    if is_cloudfront_oac_node(node) {
        return false;
    }
    if matches!(
        node_iac_type(node),
        Some("aws_cloudfront_distribution" | "AWS::CloudFront::Distribution")
    ) {
        return true;
    }
    let s = node_slug(node);
    s.contains("cloudfront") || s == "cdn"
}

pub(crate) fn is_waf_node(node: &Node) -> bool {
    if matches!(
        node_iac_type(node),
        Some(
            "aws_wafv2_web_acl"
                | "aws_waf_web_acl"
                | "aws_wafregional_web_acl"
                | "AWS::WAFv2::WebACL"
                | "AWS::WAF::WebACL"
        )
    ) {
        return true;
    }
    let s = node_slug(node);
    s == "waf"
        || s.contains("aws-waf")
        || s.contains("wafv2")
        || s.contains("web-acl")
        || s.contains("web_acl")
}

pub(crate) fn is_cognito_or_authorizer_node(node: &Node) -> bool {
    if is_apigw_authorizer_node(node) {
        return true;
    }
    if matches!(
        node_iac_type(node),
        Some("aws_cognito_user_pool" | "AWS::Cognito::UserPool")
    ) {
        return true;
    }
    node_slug(node).contains("cognito")
}

pub(crate) fn is_ecs_node(node: &Node) -> bool {
    if matches!(
        node_iac_type(node),
        Some(
            "aws_ecs_cluster"
                | "aws_ecs_service"
                | "aws_ecs_task_definition"
                | "AWS::ECS::Cluster"
                | "AWS::ECS::Service"
                | "AWS::ECS::TaskDefinition"
        )
    ) {
        return true;
    }
    if is_eks_node(node) {
        return false;
    }
    let s = node_slug(node);
    s.contains("elastic-container-service")
        || s.contains("elastic_container_service")
        || s == "ecs"
        || s.contains("ecs-service")
        || s.contains("ecs_service")
        || s.contains("ecs-cluster")
        || s.contains("ecs_cluster")
        || s.contains("fargate")
}

pub(crate) fn is_eks_node(node: &Node) -> bool {
    if matches!(
        node_iac_type(node),
        Some(
            "aws_eks_cluster"
                | "aws_eks_node_group"
                | "aws_eks_fargate_profile"
                | "AWS::EKS::Cluster"
                | "AWS::EKS::Nodegroup"
        )
    ) {
        return true;
    }
    let s = node_slug(node);
    s.contains("elastic-kubernetes-service")
        || s.contains("elastic_kubernetes_service")
        || s == "eks"
        || s.contains("eks-cluster")
        || s.contains("eks_cluster")
        || s.contains("eks-node")
}

pub(crate) fn is_log_destination_node(node: &Node) -> bool {
    is_log_group(node) || is_s3(node)
}
