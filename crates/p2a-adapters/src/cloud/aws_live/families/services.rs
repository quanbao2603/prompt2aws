//! Core AWS workload discoverers: EC2 instances, RDS, S3, Lambda, ECS, DynamoDB, SQS, SNS (`S3-4`).

use std::sync::Arc;

use p2a_ports::{BoxFuture, PortError};
use serde_json::Value;

use super::ecs::run_ecs_discovery;
use crate::cloud::aws_live::actions::{
    AwsDiscovererRegistry, AwsResourceDiscoverer, DiscovererFetchContext, DiscovererFetchOutput,
    HostStyle, JsonCursorField, PaginatedDiscoverer, PaginatedDiscovererSpec, WireProtocol,
};
use crate::cloud::aws_live::extract::{run_extractor, ExtractionAccumulator, ExtractorId};
use crate::cloud::aws_live::pagination::{
    dynamodb_next_token, ec2_next_token, marker_next_token, rds_next_token, s3_next_token,
    sns_next_token, sqs_next_token,
};

struct EcsClusterServiceDiscoverer;

impl AwsResourceDiscoverer for EcsClusterServiceDiscoverer {
    #[cfg(test)]
    fn id(&self) -> &'static str {
        "ecs:ListServices"
    }

    fn default_host(&self, region: &str) -> String {
        format!("ecs.{region}.amazonaws.com")
    }

    #[cfg(test)]
    fn iam_actions(&self) -> &'static [&'static str] {
        &[
            "ecs:ListClusters",
            "ecs:ListServices",
            "ecs:DescribeServices",
        ]
    }

    #[cfg(test)]
    fn capability_keys(&self) -> &'static [&'static str] {
        &["ecs", "fargate"]
    }

    fn matches_requested(&self, requested_trimmed: &str) -> bool {
        requested_trimmed.eq_ignore_ascii_case("ecs")
            || requested_trimmed.eq_ignore_ascii_case("fargate")
    }

    fn fetch_pages<'a>(
        &'a self,
        ctx: DiscovererFetchContext<'a>,
    ) -> BoxFuture<'a, (Result<DiscovererFetchOutput, PortError>, Vec<String>)> {
        Box::pin(async move {
            let mut ecs_acc = ExtractionAccumulator::new(ctx.wire.region, ctx.cap);
            let mut partial_failures = Vec::new();
            let output =
                run_ecs_discovery(&ctx.wire, &mut ecs_acc, &mut partial_failures, ctx.cancel)
                    .await
                    .map(|()| DiscovererFetchOutput::Resources(ecs_acc.resources));
            (output, partial_failures)
        })
    }

    fn extract(&self, acc: &mut ExtractionAccumulator<'_>, val: &Value) {
        run_extractor(ExtractorId::EcsServices, acc, val);
    }

    #[cfg(test)]
    fn sample_payload(&self) -> Value {
        serde_json::json!({
            "services": [
                { "serviceArn": "arn:aws:ecs:us-east-1:123:service/c/s", "launchType": "EC2" },
                { "serviceArn": "arn:aws:ecs:us-east-1:123:service/c/fg", "launchType": "FARGATE" }
            ]
        })
    }
}

pub(super) fn register_service_discoverers(reg: &mut AwsDiscovererRegistry) {
    let specs_before_ecs: &[PaginatedDiscovererSpec] = &[
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "ec2:DescribeInstances",
            service: "ec2",
            sigv4_service: "ec2",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "DescribeInstances",
            protocol: WireProtocol::QueryXml {
                version: "2016-11-15",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["ec2:DescribeInstances"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["ec2"],
            next_token: ec2_next_token,
            extractor: ExtractorId::Ec2Instances,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "Instances": [{ "InstanceId": "i-1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "rds:DescribeDBInstances",
            service: "rds",
            sigv4_service: "rds",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "DescribeDBInstances",
            protocol: WireProtocol::QueryXml {
                version: "2014-10-31",
            },
            cursor_param_key: "Marker",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["rds:DescribeDBInstances"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["rds"],
            next_token: rds_next_token,
            extractor: ExtractorId::RdsInstances,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "DBInstances": [{ "DBInstanceIdentifier": "db-1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "rds:DescribeDBClusters",
            service: "rds",
            sigv4_service: "rds",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "DescribeDBClusters",
            protocol: WireProtocol::QueryXml {
                version: "2014-10-31",
            },
            cursor_param_key: "Marker",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["rds:DescribeDBClusters"],
            aliases: &["aurora", "neptune"],
            #[cfg(test)]
            capability_keys: &["aurora", "neptune"],
            next_token: rds_next_token,
            extractor: ExtractorId::DbClusters,
            #[cfg(test)]
            sample_payload: || {
                serde_json::json!({
                    "DBClusters": [
                        { "DBClusterIdentifier": "aurora-1", "Engine": "aurora-postgresql" },
                        { "DBClusterIdentifier": "neptune-1", "Engine": "neptune" }
                    ]
                })
            },
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "s3:ListBuckets",
            service: "s3",
            sigv4_service: "s3",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListBuckets",
            protocol: WireProtocol::RestXml { path: "/" },
            cursor_param_key: "continuation-token",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["s3:ListAllMyBuckets"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["s3"],
            next_token: s3_next_token,
            extractor: ExtractorId::S3Buckets,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "Buckets": [{ "Name": "b-1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "lambda:ListFunctions",
            service: "lambda",
            sigv4_service: "lambda",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListFunctions",
            protocol: WireProtocol::RestJson {
                path: "/2015-03-31/functions",
            },
            cursor_param_key: "Marker",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["lambda:ListFunctions"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["lambda"],
            next_token: marker_next_token,
            extractor: ExtractorId::LambdaFunctions,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "Functions": [{ "FunctionName": "fn-1" }] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "lambda:ListEventSourceMappings",
            service: "lambda",
            sigv4_service: "lambda",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListEventSourceMappings",
            protocol: WireProtocol::RestJson {
                path: "/2015-03-31/event-source-mappings",
            },
            cursor_param_key: "Marker",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["lambda:ListEventSourceMappings"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &[],
            next_token: marker_next_token,
            extractor: ExtractorId::LambdaEventSources,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "EventSourceMappings": [] }),
        },
    ];
    for &spec in specs_before_ecs {
        reg.register(Arc::new(PaginatedDiscoverer(spec)));
    }
    reg.register(Arc::new(EcsClusterServiceDiscoverer));

    let specs_after_ecs: &[PaginatedDiscovererSpec] = &[
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "dynamodb:ListTables",
            service: "dynamodb",
            sigv4_service: "dynamodb",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListTables",
            protocol: WireProtocol::JsonRpc {
                amz_target: "DynamoDB_20120810.ListTables",
                content_type: "application/x-amz-json-1.0",
                default_body: "{}",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::ExclusiveStartTableName,
            #[cfg(test)]
            iam_actions: &["dynamodb:ListTables"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["dynamodb"],
            next_token: dynamodb_next_token,
            extractor: ExtractorId::DynamodbTables,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "TableNames": ["t-1"] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "sqs:ListQueues",
            service: "sqs",
            sigv4_service: "sqs",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListQueues",
            protocol: WireProtocol::QueryXml {
                version: "2012-11-05",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["sqs:ListQueues"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["sqs"],
            next_token: sqs_next_token,
            extractor: ExtractorId::SqsQueues,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "QueueUrls": ["https://sqs.us-east-1.amazonaws.com/123/q1"] }),
        },
        PaginatedDiscovererSpec {
            #[cfg(test)]
            id: "sns:ListTopics",
            service: "sns",
            sigv4_service: "sns",
            host_style: HostStyle::Regional,
            is_global_us_east_1: false,
            action_name: "ListTopics",
            protocol: WireProtocol::QueryXml {
                version: "2010-03-31",
            },
            cursor_param_key: "NextToken",
            json_cursor: JsonCursorField::None,
            #[cfg(test)]
            iam_actions: &["sns:ListTopics"],
            aliases: &[],
            #[cfg(test)]
            capability_keys: &["sns"],
            next_token: sns_next_token,
            extractor: ExtractorId::SnsTopics,
            #[cfg(test)]
            sample_payload: || serde_json::json!({ "Topics": [{ "TopicArn": "arn:aws:sns:us-east-1:123:t1" }] }),
        },
    ];
    for &spec in specs_after_ecs {
        reg.register(Arc::new(PaginatedDiscoverer(spec)));
    }
}
