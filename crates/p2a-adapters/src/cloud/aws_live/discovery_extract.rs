//! Accumulator context and exhaustive action dispatch for AWS discovery responses.

use std::collections::BTreeSet;

use p2a_ports::{DiscoveredRelation, DiscoveredResource};
use serde_json::Value;

use super::actions::DiscoveryAction;
use super::{extract_extended, extract_network, extract_services};

/// Stateful bounded accumulator collecting discovered AWS resources, relations, and
/// public-subnet routing hints across paginated `DiscoveryAction` pages.
pub(super) struct ExtractionAccumulator<'a> {
    pub region: &'a str,
    pub public_subnets: BTreeSet<String>,
    pub resources: Vec<DiscoveredResource>,
    pub relations: Vec<DiscoveredRelation>,
    pub cap: usize,
    pub truncated: bool,
}

impl<'a> ExtractionAccumulator<'a> {
    pub(super) fn new(region: &'a str, cap: usize) -> Self {
        Self {
            region,
            public_subnets: BTreeSet::new(),
            resources: Vec::new(),
            relations: Vec::new(),
            cap,
            truncated: false,
        }
    }

    pub(super) fn push_resource(&mut self, res: DiscoveredResource) {
        if self.resources.len() >= self.cap {
            self.truncated = true;
        } else {
            self.resources.push(res);
        }
    }

    pub(super) fn has_load_balancers(&self) -> bool {
        self.resources.iter().any(|r| r.resource_kind == "alb")
    }

    pub(super) fn extract(&mut self, action: DiscoveryAction, val: &Value) {
        match action {
            DiscoveryAction::Ec2DescribeRouteTables => {
                extract_network::collect_public_subnets_from_route_tables(
                    val,
                    &mut self.public_subnets,
                );
            }
            DiscoveryAction::Ec2DescribeVpcs => extract_network::extract_vpcs(self, val),
            DiscoveryAction::Ec2DescribeSubnets => extract_network::extract_subnets(self, val),
            DiscoveryAction::Ec2DescribeNatGateways => {
                extract_network::extract_nat_gateways(self, val);
            }
            DiscoveryAction::Ec2DescribeInternetGateways => {
                extract_network::extract_internet_gateways(self, val);
            }
            DiscoveryAction::ElbDescribeLoadBalancers => {
                extract_network::extract_load_balancers(self, val);
            }
            DiscoveryAction::ElbDescribeTargetHealth => {
                extract_network::extract_target_health(self, val);
            }
            DiscoveryAction::CloudFrontListDistributions => {
                extract_network::extract_cloudfront_distributions(self, val);
            }
            DiscoveryAction::Ec2DescribeInstances => {
                extract_services::extract_ec2_instances(self, val);
            }
            DiscoveryAction::RdsDescribeDbInstances => {
                extract_services::extract_rds_instances(self, val);
            }
            DiscoveryAction::S3ListBuckets => extract_services::extract_s3_buckets(self, val),
            DiscoveryAction::LambdaListFunctions => {
                extract_services::extract_lambda_functions(self, val);
            }
            DiscoveryAction::LambdaListEventSourceMappings => {
                extract_services::extract_lambda_event_sources(self, val);
            }
            DiscoveryAction::EcsListServices => extract_services::extract_ecs_services(self, val),
            DiscoveryAction::DynamoDbListTables => {
                extract_services::extract_dynamodb_tables(self, val);
            }
            DiscoveryAction::SqsListQueues => extract_services::extract_sqs_queues(self, val),
            DiscoveryAction::SnsListTopics => extract_services::extract_sns_topics(self, val),
            DiscoveryAction::ApiGatewayGetApis => {
                extract_extended::extract_apigateway_apis(self, val);
            }
            DiscoveryAction::ApiGatewayGetRestApis => {
                extract_extended::extract_rest_apigateway_apis(self, val);
            }
            DiscoveryAction::CognitoListUserPools => {
                extract_extended::extract_cognito_user_pools(self, val);
            }
            DiscoveryAction::EventBridgeListEventBuses => {
                extract_extended::extract_eventbridge_buses(self, val);
            }
            DiscoveryAction::StepFunctionsListStateMachines => {
                extract_extended::extract_stepfunctions_state_machines(self, val);
            }
            DiscoveryAction::AppSyncListGraphqlApis => {
                extract_extended::extract_appsync_apis(self, val);
            }
            DiscoveryAction::EksListClusters => {
                extract_extended::extract_eks_clusters(self, val);
            }
            DiscoveryAction::ElastiCacheDescribeCacheClusters => {
                extract_extended::extract_elasticache_clusters(self, val);
            }
            DiscoveryAction::Route53ListHostedZones => {
                extract_extended::extract_route53_hosted_zones(self, val);
            }
            DiscoveryAction::Wafv2ListWebAcls => {
                extract_extended::extract_wafv2_web_acls(self, val);
            }
            DiscoveryAction::KmsListKeys => {
                extract_extended::extract_kms_keys(self, val);
            }
            DiscoveryAction::SecretsManagerListSecrets => {
                extract_extended::extract_secrets_manager_secrets(self, val);
            }
            DiscoveryAction::EfsDescribeFileSystems => {
                extract_extended::extract_efs_file_systems(self, val);
            }
            DiscoveryAction::EcrDescribeRepositories => {
                extract_extended::extract_ecr_repositories(self, val);
            }
            DiscoveryAction::OpenSearchListDomainNames => {
                extract_extended::extract_opensearch_domains(self, val);
            }
        }
    }
}

pub(super) fn str_field<'a>(val: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for &key in keys {
        if let Some(s) = val
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some(s);
        }
    }
    None
}

pub(super) fn array_at<'a>(val: &'a Value, paths: &[&[&str]]) -> Option<&'a Vec<Value>> {
    for path in paths {
        let mut cur = val;
        let mut ok = true;
        for &seg in *path {
            let Some(next) = cur.get(seg) else {
                ok = false;
                break;
            };
            cur = next;
        }
        if ok {
            if let Some(arr) = cur.as_array() {
                return Some(arr);
            }
        }
    }
    None
}

pub(super) fn values_at<'a>(val: &'a Value, paths: &[&[&str]]) -> Vec<&'a Value> {
    for path in paths {
        let mut cur = val;
        let mut ok = true;
        for &seg in *path {
            let Some(next) = cur.get(seg) else {
                ok = false;
                break;
            };
            cur = next;
        }
        if ok {
            if let Some(arr) = cur.as_array() {
                return arr.iter().collect();
            }
            if cur.is_object() {
                return vec![cur];
            }
        }
    }
    Vec::new()
}

pub(super) fn extract_tag_name(val: &Value) -> Option<String> {
    let tags = array_at(val, &[&["Tags"], &["tagSet", "item"]])?;
    tags.iter().find_map(|t| {
        if str_field(t, &["Key", "key"]) == Some("Name") {
            str_field(t, &["Value", "value"]).map(str::to_string)
        } else {
            None
        }
    })
}
