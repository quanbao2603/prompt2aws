//! Exhaustive AWS read-only discovery action catalog, wire protocol descriptors,
//! and authoritative IAM policy action list (`DISCOVERY_IAM_ACTIONS`).

/// Wire protocol family and endpoint metadata for a [`DiscoveryAction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WireProtocol {
    QueryXml {
        version: &'static str,
    },
    RestXml {
        path: &'static str,
    },
    RestJson {
        path: &'static str,
    },
    JsonRpc {
        amz_target: &'static str,
        content_type: &'static str,
        default_body: &'static str,
    },
}

/// Exhaustive set of read-only AWS discovery actions; every variant has a dedicated handler
/// (compile-time guarantee against silently dropped actions, `P1-7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DiscoveryAction {
    Ec2DescribeVpcs,
    Ec2DescribeRouteTables,
    Ec2DescribeSubnets,
    Ec2DescribeInstances,
    Ec2DescribeNatGateways,
    Ec2DescribeInternetGateways,
    ElbDescribeLoadBalancers,
    ElbDescribeTargetHealth,
    RdsDescribeDbInstances,
    S3ListBuckets,
    LambdaListFunctions,
    LambdaListEventSourceMappings,
    EcsListServices,
    DynamoDbListTables,
    SqsListQueues,
    SnsListTopics,
    CloudFrontListDistributions,
    ApiGatewayGetApis,
    CognitoListUserPools,
    EventBridgeListEventBuses,
    StepFunctionsListStateMachines,
    AppSyncListGraphqlApis,
}

impl DiscoveryAction {
    pub(super) const ALL: &'static [Self] = &[
        Self::Ec2DescribeVpcs,
        Self::Ec2DescribeRouteTables,
        Self::Ec2DescribeSubnets,
        Self::Ec2DescribeInstances,
        Self::Ec2DescribeNatGateways,
        Self::Ec2DescribeInternetGateways,
        Self::ElbDescribeLoadBalancers,
        Self::ElbDescribeTargetHealth,
        Self::RdsDescribeDbInstances,
        Self::S3ListBuckets,
        Self::LambdaListFunctions,
        Self::LambdaListEventSourceMappings,
        Self::EcsListServices,
        Self::DynamoDbListTables,
        Self::SqsListQueues,
        Self::SnsListTopics,
        Self::CloudFrontListDistributions,
        Self::ApiGatewayGetApis,
        Self::CognitoListUserPools,
        Self::EventBridgeListEventBuses,
        Self::StepFunctionsListStateMachines,
        Self::AppSyncListGraphqlApis,
    ];

    pub(super) const fn service(self) -> &'static str {
        match self {
            Self::Ec2DescribeVpcs
            | Self::Ec2DescribeRouteTables
            | Self::Ec2DescribeSubnets
            | Self::Ec2DescribeInstances
            | Self::Ec2DescribeNatGateways
            | Self::Ec2DescribeInternetGateways => "ec2",
            Self::ElbDescribeLoadBalancers | Self::ElbDescribeTargetHealth => {
                "elasticloadbalancing"
            }
            Self::RdsDescribeDbInstances => "rds",
            Self::S3ListBuckets => "s3",
            Self::LambdaListFunctions | Self::LambdaListEventSourceMappings => "lambda",
            Self::EcsListServices => "ecs",
            Self::DynamoDbListTables => "dynamodb",
            Self::SqsListQueues => "sqs",
            Self::SnsListTopics => "sns",
            Self::CloudFrontListDistributions => "cloudfront",
            Self::ApiGatewayGetApis => "apigateway",
            Self::CognitoListUserPools => "cognito",
            Self::EventBridgeListEventBuses => "eventbridge",
            Self::StepFunctionsListStateMachines => "stepfunctions",
            Self::AppSyncListGraphqlApis => "appsync",
        }
    }

    pub(super) const fn sigv4_service(self) -> &'static str {
        match self {
            Self::CognitoListUserPools => "cognito-idp",
            Self::EventBridgeListEventBuses => "events",
            Self::StepFunctionsListStateMachines => "states",
            _ => self.service(),
        }
    }

    pub(super) const fn action_name(self) -> &'static str {
        match self {
            Self::Ec2DescribeVpcs => "DescribeVpcs",
            Self::Ec2DescribeRouteTables => "DescribeRouteTables",
            Self::Ec2DescribeSubnets => "DescribeSubnets",
            Self::Ec2DescribeInstances => "DescribeInstances",
            Self::Ec2DescribeNatGateways => "DescribeNatGateways",
            Self::Ec2DescribeInternetGateways => "DescribeInternetGateways",
            Self::ElbDescribeLoadBalancers => "DescribeLoadBalancers",
            Self::ElbDescribeTargetHealth => "DescribeTargetHealth",
            Self::RdsDescribeDbInstances => "DescribeDBInstances",
            Self::S3ListBuckets => "ListBuckets",
            Self::LambdaListFunctions => "ListFunctions",
            Self::LambdaListEventSourceMappings => "ListEventSourceMappings",
            Self::EcsListServices => "ListServices",
            Self::DynamoDbListTables => "ListTables",
            Self::SqsListQueues => "ListQueues",
            Self::SnsListTopics => "ListTopics",
            Self::CloudFrontListDistributions => "ListDistributions",
            Self::ApiGatewayGetApis => "GetApis",
            Self::CognitoListUserPools => "ListUserPools",
            Self::EventBridgeListEventBuses => "ListEventBuses",
            Self::StepFunctionsListStateMachines => "ListStateMachines",
            Self::AppSyncListGraphqlApis => "ListGraphqlApis",
        }
    }

    pub(super) const fn protocol(self) -> WireProtocol {
        match self {
            Self::Ec2DescribeVpcs
            | Self::Ec2DescribeRouteTables
            | Self::Ec2DescribeSubnets
            | Self::Ec2DescribeInstances
            | Self::Ec2DescribeNatGateways
            | Self::Ec2DescribeInternetGateways => WireProtocol::QueryXml {
                version: "2016-11-15",
            },
            Self::ElbDescribeLoadBalancers | Self::ElbDescribeTargetHealth => {
                WireProtocol::QueryXml {
                    version: "2015-12-01",
                }
            }
            Self::RdsDescribeDbInstances => WireProtocol::QueryXml {
                version: "2014-10-31",
            },
            Self::SqsListQueues => WireProtocol::QueryXml {
                version: "2012-11-05",
            },
            Self::SnsListTopics => WireProtocol::QueryXml {
                version: "2010-03-31",
            },
            Self::S3ListBuckets => WireProtocol::RestXml { path: "/" },
            Self::CloudFrontListDistributions => WireProtocol::RestXml {
                path: "/2020-05-31/distribution",
            },
            Self::LambdaListFunctions => WireProtocol::RestJson {
                path: "/2015-03-31/functions",
            },
            Self::LambdaListEventSourceMappings => WireProtocol::RestJson {
                path: "/2015-03-31/event-source-mappings",
            },
            Self::ApiGatewayGetApis => WireProtocol::RestJson { path: "/v2/apis" },
            Self::AppSyncListGraphqlApis => WireProtocol::RestJson { path: "/v1/apis" },
            Self::DynamoDbListTables => WireProtocol::JsonRpc {
                amz_target: "DynamoDB_20120810.ListTables",
                content_type: "application/x-amz-json-1.0",
                default_body: "{}",
            },
            Self::EcsListServices => WireProtocol::JsonRpc {
                amz_target: "AmazonEC2ContainerServiceV20141113.ListServices",
                content_type: "application/x-amz-json-1.1",
                default_body: "{}",
            },
            Self::CognitoListUserPools => WireProtocol::JsonRpc {
                amz_target: "AWSCognitoIdentityProviderService.ListUserPools",
                content_type: "application/x-amz-json-1.1",
                default_body: "{\"MaxResults\":60}",
            },
            Self::EventBridgeListEventBuses => WireProtocol::JsonRpc {
                amz_target: "AWSEvents.ListEventBuses",
                content_type: "application/x-amz-json-1.1",
                default_body: "{}",
            },
            Self::StepFunctionsListStateMachines => WireProtocol::JsonRpc {
                amz_target: "AWSStepFunctions.ListStateMachines",
                content_type: "application/x-amz-json-1.0",
                default_body: "{}",
            },
        }
    }

    pub(super) fn sigv4_region(self, request_region: &str) -> &str {
        match self {
            Self::CloudFrontListDistributions => "us-east-1",
            _ => request_region,
        }
    }

    pub(super) fn default_host(self, region: &str) -> String {
        match self {
            Self::CloudFrontListDistributions => "cloudfront.amazonaws.com".to_string(),
            _ => format!("{}.{}.amazonaws.com", self.sigv4_service(), region),
        }
    }

    pub(super) const fn cursor_param_key(self) -> &'static str {
        match self {
            Self::ElbDescribeLoadBalancers
            | Self::ElbDescribeTargetHealth
            | Self::RdsDescribeDbInstances
            | Self::CloudFrontListDistributions
            | Self::LambdaListFunctions
            | Self::LambdaListEventSourceMappings => "Marker",
            Self::S3ListBuckets => "continuation-token",
            Self::ApiGatewayGetApis | Self::AppSyncListGraphqlApis => "nextToken",
            _ => "NextToken",
        }
    }

    pub(super) fn json_rpc_payload(self, default_body: &str, next_token: Option<&str>) -> String {
        let Some(tok) = next_token else {
            return default_body.to_string();
        };
        let escaped = serde_json::Value::String(tok.to_string()).to_string();
        match self {
            Self::DynamoDbListTables => format!("{{\"ExclusiveStartTableName\":{escaped}}}"),
            Self::CognitoListUserPools => {
                format!("{{\"MaxResults\":60,\"NextToken\":{escaped}}}")
            }
            Self::EventBridgeListEventBuses => format!("{{\"NextToken\":{escaped}}}"),
            Self::StepFunctionsListStateMachines => format!("{{\"nextToken\":{escaped}}}"),
            _ => default_body.to_string(),
        }
    }

    #[cfg(test)]
    pub(super) const fn iam_actions(self) -> &'static [&'static str] {
        match self {
            Self::Ec2DescribeVpcs => &["ec2:DescribeVpcs"],
            Self::Ec2DescribeRouteTables => &["ec2:DescribeRouteTables"],
            Self::Ec2DescribeSubnets => &["ec2:DescribeSubnets"],
            Self::Ec2DescribeInstances => &["ec2:DescribeInstances"],
            Self::Ec2DescribeNatGateways => &["ec2:DescribeNatGateways"],
            Self::Ec2DescribeInternetGateways => &["ec2:DescribeInternetGateways"],
            Self::ElbDescribeLoadBalancers => &["elasticloadbalancing:DescribeLoadBalancers"],
            Self::ElbDescribeTargetHealth => &["elasticloadbalancing:DescribeTargetHealth"],
            Self::RdsDescribeDbInstances => &["rds:DescribeDBInstances"],
            Self::S3ListBuckets => &["s3:ListAllMyBuckets"],
            Self::LambdaListFunctions => &["lambda:ListFunctions"],
            Self::LambdaListEventSourceMappings => &["lambda:ListEventSourceMappings"],
            Self::EcsListServices => &[
                "ecs:ListClusters",
                "ecs:ListServices",
                "ecs:DescribeServices",
            ],
            Self::DynamoDbListTables => &["dynamodb:ListTables"],
            Self::SqsListQueues => &["sqs:ListQueues"],
            Self::SnsListTopics => &["sns:ListTopics"],
            Self::CloudFrontListDistributions => &["cloudfront:ListDistributions"],
            Self::ApiGatewayGetApis => &["apigateway:GET"],
            Self::CognitoListUserPools => &["cognito-idp:ListUserPools"],
            Self::EventBridgeListEventBuses => &["events:ListEventBuses"],
            Self::StepFunctionsListStateMachines => &["states:ListStateMachines"],
            Self::AppSyncListGraphqlApis => &["appsync:ListGraphqlApis"],
        }
    }
}

/// Complete, authoritative list of strictly Read-Only IAM actions required by `aws-live`
/// discovery (`DiscoveryAction::ALL`), CloudWatch Logs (`FilterLogEvents`), and Pricing (`GetProducts`).
pub const DISCOVERY_IAM_ACTIONS: &[&str] = &[
    "ec2:DescribeVpcs",
    "ec2:DescribeRouteTables",
    "ec2:DescribeSubnets",
    "ec2:DescribeInstances",
    "ec2:DescribeNatGateways",
    "ec2:DescribeInternetGateways",
    "elasticloadbalancing:DescribeLoadBalancers",
    "elasticloadbalancing:DescribeTargetHealth",
    "rds:DescribeDBInstances",
    "s3:ListAllMyBuckets",
    "lambda:ListFunctions",
    "lambda:ListEventSourceMappings",
    "ecs:ListClusters",
    "ecs:ListServices",
    "ecs:DescribeServices",
    "dynamodb:ListTables",
    "sqs:ListQueues",
    "sns:ListTopics",
    "cloudfront:ListDistributions",
    "apigateway:GET",
    "cognito-idp:ListUserPools",
    "events:ListEventBuses",
    "states:ListStateMachines",
    "appsync:ListGraphqlApis",
    "logs:FilterLogEvents",
    "pricing:GetProducts",
];
