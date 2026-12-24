//! AWS Live response extraction accumulator, extractor dispatch enum, and domain extractors.

mod accumulator;
mod api_security;
mod compute_storage;
mod databases;
mod messaging_workflow;
mod network;

use serde_json::Value;

pub(super) use accumulator::ExtractionAccumulator;
pub(super) use network::{extract_target_groups, extract_target_health_for_lbs};

/// Declarative extractor selector paired with [`super::pagination::PaginatedDiscovererSpec`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExtractorId {
    Vpcs,
    Subnets,
    RouteTables,
    NatGateways,
    InternetGateways,
    LoadBalancers,
    CloudfrontDistributions,
    TargetHealth,
    Ec2Instances,
    RdsInstances,
    DbClusters,
    S3Buckets,
    LambdaFunctions,
    LambdaEventSources,
    EcsServices,
    DynamodbTables,
    SqsQueues,
    SnsTopics,
    ApigatewayApis,
    RestApigatewayApis,
    CognitoUserPools,
    EventbridgeBuses,
    StepfunctionsStateMachines,
    AppsyncApis,
    EksClusters,
    ElasticacheClusters,
    Route53HostedZones,
    Wafv2WebAcls,
    KmsKeys,
    SecretsManagerSecrets,
    EfsFileSystems,
    EcrRepositories,
    OpensearchDomains,
}

pub(super) fn run_extractor(id: ExtractorId, acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    match id {
        ExtractorId::Vpcs => network::extract_vpcs(acc, val),
        ExtractorId::Subnets => network::extract_subnets(acc, val),
        ExtractorId::RouteTables => {
            network::collect_public_subnets_from_route_tables(val, &mut acc.public_subnets)
        }
        ExtractorId::NatGateways => network::extract_nat_gateways(acc, val),
        ExtractorId::InternetGateways => network::extract_internet_gateways(acc, val),
        ExtractorId::LoadBalancers => network::extract_load_balancers(acc, val),
        ExtractorId::CloudfrontDistributions => network::extract_cloudfront_distributions(acc, val),
        ExtractorId::TargetHealth => network::extract_target_health(acc, val),
        ExtractorId::Ec2Instances => compute_storage::extract_ec2_instances(acc, val),
        ExtractorId::RdsInstances => databases::extract_rds_instances(acc, val),
        ExtractorId::DbClusters => databases::extract_db_clusters(acc, val),
        ExtractorId::S3Buckets => compute_storage::extract_s3_buckets(acc, val),
        ExtractorId::LambdaFunctions => compute_storage::extract_lambda_functions(acc, val),
        ExtractorId::LambdaEventSources => compute_storage::extract_lambda_event_sources(acc, val),
        ExtractorId::EcsServices => compute_storage::extract_ecs_services(acc, val),
        ExtractorId::DynamodbTables => databases::extract_dynamodb_tables(acc, val),
        ExtractorId::SqsQueues => messaging_workflow::extract_sqs_queues(acc, val),
        ExtractorId::SnsTopics => messaging_workflow::extract_sns_topics(acc, val),
        ExtractorId::ApigatewayApis => api_security::extract_apigateway_apis(acc, val),
        ExtractorId::RestApigatewayApis => api_security::extract_rest_apigateway_apis(acc, val),
        ExtractorId::CognitoUserPools => api_security::extract_cognito_user_pools(acc, val),
        ExtractorId::EventbridgeBuses => messaging_workflow::extract_eventbridge_buses(acc, val),
        ExtractorId::StepfunctionsStateMachines => {
            messaging_workflow::extract_stepfunctions_state_machines(acc, val)
        }
        ExtractorId::AppsyncApis => messaging_workflow::extract_appsync_apis(acc, val),
        ExtractorId::EksClusters => compute_storage::extract_eks_clusters(acc, val),
        ExtractorId::ElasticacheClusters => databases::extract_elasticache_clusters(acc, val),
        ExtractorId::Route53HostedZones => api_security::extract_route53_hosted_zones(acc, val),
        ExtractorId::Wafv2WebAcls => api_security::extract_wafv2_web_acls(acc, val),
        ExtractorId::KmsKeys => api_security::extract_kms_keys(acc, val),
        ExtractorId::SecretsManagerSecrets => {
            api_security::extract_secrets_manager_secrets(acc, val)
        }
        ExtractorId::EfsFileSystems => api_security::extract_efs_file_systems(acc, val),
        ExtractorId::EcrRepositories => api_security::extract_ecr_repositories(acc, val),
        ExtractorId::OpensearchDomains => databases::extract_opensearch_domains(acc, val),
    }
}
