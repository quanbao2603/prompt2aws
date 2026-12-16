//! Extended AWS discoverers: API Gateway, Cognito, EventBridge, Step Functions, AppSync,
//! EKS, ElastiCache, Route 53, WAFv2, KMS, Secrets Manager, EFS, ECR, OpenSearch (`S3-4`).

use std::sync::Arc;

use super::actions::{
    AwsDiscovererRegistry, HostStyle, JsonCursorField, PaginatedDiscoverer,
    PaginatedDiscovererSpec, WireProtocol,
};
use super::cursors::{
    elasticache_next_token, kms_next_token, next_marker_only, no_pagination,
    pascal_or_camel_next_token, position_next_token, route53_next_token,
};
use super::extract_extended;

pub(super) fn register_extended_discoverers(reg: &mut AwsDiscovererRegistry) {
    let specs: &[PaginatedDiscovererSpec] = &[
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "apigateway:GetApis",
            service: "apigateway",
            sigv4_service: "apigateway",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "GetApis",
            protocol: WireProtocol::RestJson { path: "/v2/apis" },
            cursor_param_key: "nextToken",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["apigateway:GET"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["apigateway"],
            next_token: pascal_or_camel_next_token,
            extractor: extract_extended::extract_apigateway_apis,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "items": [{ "apiId": "api-1", "name": "http" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "apigateway:GetRestApis",
            service: "apigateway",
            sigv4_service: "apigateway",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "GetRestApis",
            protocol: WireProtocol::RestJson { path: "/restapis" },
            cursor_param_key: "position",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &[],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &[],
            next_token: position_next_token,
            extractor: extract_extended::extract_rest_apigateway_apis,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "item": [{ "id": "rest-1", "name": "rest" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "cognito:ListUserPools",
            service: "cognito",
            sigv4_service: "cognito-idp",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListUserPools",
            protocol: WireProtocol::JsonRpc {
                amz_target: "AWSCognitoIdentityProviderService.ListUserPools",
                content_type: "application/x-amz-json-1.1",
                default_body: "{\"MaxResults\":60}",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::CognitoNextToken,
            #[cfg(test)]
            iam_actions: &["cognito-idp:ListUserPools"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["cognito"],
            next_token: pascal_or_camel_next_token,
            extractor: extract_extended::extract_cognito_user_pools,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "UserPools": [{ "Id": "pool-1", "Name": "p1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "eventbridge:ListEventBuses",
            service: "eventbridge",
            sigv4_service: "events",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListEventBuses",
            protocol: WireProtocol::JsonRpc {
                amz_target: "AWSEvents.ListEventBuses",
                content_type: "application/x-amz-json-1.1",
                default_body: "{}",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::PascalNextToken,
            #[cfg(test)]
            iam_actions: &["events:ListEventBuses"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["eventbridge"],
            next_token: pascal_or_camel_next_token,
            extractor: extract_extended::extract_eventbridge_buses,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "EventBuses": [{ "Name": "default" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "stepfunctions:ListStateMachines",
            service: "stepfunctions",
            sigv4_service: "states",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListStateMachines",
            protocol: WireProtocol::JsonRpc {
                amz_target: "AWSStepFunctions.ListStateMachines",
                content_type: "application/x-amz-json-1.0",
                default_body: "{}",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::CamelNextToken,
            #[cfg(test)]
            iam_actions: &["states:ListStateMachines"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["stepfunctions"],
            next_token: pascal_or_camel_next_token,
            extractor: extract_extended::extract_stepfunctions_state_machines,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "stateMachines": [{ "stateMachineArn": "arn:sm", "name": "sm1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "appsync:ListGraphqlApis",
            service: "appsync",
            sigv4_service: "appsync",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListGraphqlApis",
            protocol: WireProtocol::RestJson { path: "/v1/apis" },
            cursor_param_key: "nextToken",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["appsync:ListGraphqlApis"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["appsync"],
            next_token: pascal_or_camel_next_token,
            extractor: extract_extended::extract_appsync_apis,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "graphqlApis": [{ "apiId": "as-1", "name": "as" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "eks:ListClusters",
            service: "eks",
            sigv4_service: "eks",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListClusters",
            protocol: WireProtocol::RestJson { path: "/clusters" },
            cursor_param_key: "nextToken",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["eks:ListClusters"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["eks"],
            next_token: pascal_or_camel_next_token,
            extractor: extract_extended::extract_eks_clusters,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "clusters": ["eks-1"] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "elasticache:DescribeCacheClusters",
            service: "elasticache",
            sigv4_service: "elasticache",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "DescribeCacheClusters",
            protocol: WireProtocol::QueryXml {
                version: "2015-02-02",
            },
            cursor_param_key: "Marker",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["elasticache:DescribeCacheClusters"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["elasticache"],
            next_token: elasticache_next_token,
            extractor: extract_extended::extract_elasticache_clusters,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "CacheClusters": [{ "CacheClusterId": "redis-1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "route53:ListHostedZones",
            service: "route53",
            sigv4_service: "route53",
            host_style: HostStyle::GlobalFixed("route53.amazonaws.com"),
            is_global_us_east_1: true,
            action_name: "ListHostedZones",
            protocol: WireProtocol::RestXml {
                path: "/2013-04-01/hostedzone",
            },
            cursor_param_key: "marker",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["route53:ListHostedZones"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["route53"],
            next_token: route53_next_token,
            extractor: extract_extended::extract_route53_hosted_zones,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "HostedZones": [{ "Id": "Z1", "Name": "example.com." }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "wafv2:ListWebAcls",
            service: "wafv2",
            sigv4_service: "wafv2",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListWebACLs",
            protocol: WireProtocol::JsonRpc {
                amz_target: "AWSWAF_20190729.ListWebACLs",
                content_type: "application/x-amz-json-1.1",
                default_body: "{\"Scope\":\"REGIONAL\"}",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::WafNextMarker,
            #[cfg(test)]
            iam_actions: &["wafv2:ListWebACLs"],
            aliases: &["waf"],
            #[cfg(test)]
            capability_keys: &["waf"],
            next_token: next_marker_only,
            extractor: extract_extended::extract_wafv2_web_acls,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "WebACLs": [{ "Id": "w1", "Name": "waf-1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "kms:ListKeys",
            service: "kms",
            sigv4_service: "kms",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListKeys",
            protocol: WireProtocol::JsonRpc {
                amz_target: "TrentService.ListKeys",
                content_type: "application/x-amz-json-1.1",
                default_body: "{}",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::KmsMarker,
            #[cfg(test)]
            iam_actions: &["kms:ListKeys"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["kms"],
            next_token: kms_next_token,
            extractor: extract_extended::extract_kms_keys,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "Keys": [{ "KeyId": "k1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "secretsmanager:ListSecrets",
            service: "secretsmanager",
            sigv4_service: "secretsmanager",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListSecrets",
            protocol: WireProtocol::JsonRpc {
                amz_target: "secretsmanager.ListSecrets",
                content_type: "application/x-amz-json-1.1",
                default_body: "{}",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::PascalNextToken,
            #[cfg(test)]
            iam_actions: &["secretsmanager:ListSecrets"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["secretsmanager"],
            next_token: pascal_or_camel_next_token,
            extractor: extract_extended::extract_secrets_manager_secrets,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "SecretList": [{ "Name": "s1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "efs:DescribeFileSystems",
            service: "efs",
            sigv4_service: "elasticfilesystem",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "DescribeFileSystems",
            protocol: WireProtocol::RestJson {
                path: "/2015-02-01/file-systems",
            },
            cursor_param_key: "Marker",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["elasticfilesystem:DescribeFileSystems"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["efs"],
            next_token: next_marker_only,
            extractor: extract_extended::extract_efs_file_systems,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "FileSystems": [{ "FileSystemId": "fs-1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "ecr:DescribeRepositories",
            service: "ecr",
            sigv4_service: "ecr",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "DescribeRepositories",
            protocol: WireProtocol::JsonRpc {
                amz_target: "AmazonEC2ContainerRegistry_V20150921.DescribeRepositories",
                content_type: "application/x-amz-json-1.1",
                default_body: "{}",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::CamelNextToken,
            #[cfg(test)]
            iam_actions: &["ecr:DescribeRepositories"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["ecr"],
            next_token: pascal_or_camel_next_token,
            extractor: extract_extended::extract_ecr_repositories,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "repositories": [{ "repositoryName": "r1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "opensearch:ListDomainNames",
            service: "opensearch",
            sigv4_service: "es",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListDomainNames",
            protocol: WireProtocol::RestJson {
                path: "/2021-01-01/domain",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["es:ListDomainNames"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["opensearch"],
            next_token: no_pagination,
            extractor: extract_extended::extract_opensearch_domains,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "DomainNames": [{ "DomainName": "os-1" }] }),
        },
    ];
    for &spec in specs {
        reg.register(Arc::new(PaginatedDiscoverer(spec)));
    }
}
