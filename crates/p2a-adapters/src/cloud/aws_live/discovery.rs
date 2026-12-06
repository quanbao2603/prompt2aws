//! Read-only AWS Live Discovery adapter (`AwsLiveDiscoveryAdapter`) and exhaustive
//! `DiscoveryAction` pagination runner.

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use p2a_ports::{
    port_error_codes, BoxFuture, CancellationCheck, CloudDiscoveryPort, CloudTargetKind,
    DiscoveredGraph, DiscoveryRequest, PortError, PortErrorCategory, MAX_DISCOVERED_RESOURCES,
};
use p2a_schema::catalog::CapabilityMatrix;
use serde_json::Value;

use crate::ai::http_transport::{read_bounded_response_bytes, validate_url_with_dns_async};
use crate::cloud::capabilities::aws_live_capabilities;
use crate::cloud::sigv4::{sign_aws_request, AwsCredentials, SigV4Request};

use super::client::{
    aws_percent_encode, build_aws_http_client, classify_aws_http_status, redact_reqwest_error,
    unwrap_pooled_client, AwsLiveConfig, MAX_THROTTLE_ATTEMPTS, TOTAL_SCAN_TIMEOUT,
};
use super::discovery_extract::ExtractionAccumulator;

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

/// Cohesive request parameters for a single paginated read-only AWS Query/JSON call.
struct ServiceJsonCall<'a> {
    client: &'a reqwest::Client,
    creds: &'a AwsCredentials,
    service: &'a str,
    sigv4_service: &'a str,
    region: &'a str,
    action: &'a str,
    next_token: Option<&'a str>,
}

/// Read-only AWS Live Discovery adapter supporting EC2, ELBv2, RDS, S3, Lambda, ECS, DynamoDB, SQS, SNS, CloudFront.
#[derive(Debug, Clone)]
pub struct AwsLiveDiscoveryAdapter {
    config: AwsLiveConfig,
    client: Result<reqwest::Client, String>,
}

impl AwsLiveDiscoveryAdapter {
    pub fn new(config: AwsLiveConfig) -> Self {
        Self {
            config,
            client: build_aws_http_client(),
        }
    }

    async fn call_service_json(
        &self,
        call: &ServiceJsonCall<'_>,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, PortError> {
        let mut query = format!("Action={}", aws_percent_encode(call.action));
        if let Some(tok) = call.next_token {
            query.push_str("&NextToken=");
            query.push_str(&aws_percent_encode(tok));
        }

        let default_host = if call.sigv4_service == "cloudfront" {
            "cloudfront.amazonaws.com".to_string()
        } else {
            format!("{}.{}.amazonaws.com", call.sigv4_service, call.region)
        };
        let override_path = format!("/aws/{}", call.service);
        let (url, host, path) =
            self.config
                .resolve_target(&default_host, &override_path, Some(&query))?;
        validate_url_with_dns_async(&self.config.net_policy, &url).await?;

        let context = format!("AWS {}:{}", call.service, call.action);
        let mut last_err = PortError::new(
            port_error_codes::NETWORK_ERROR,
            PortErrorCategory::Network,
            "request failed",
            true,
        );

        for attempt in 0..MAX_THROTTLE_ATTEMPTS {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let signed = sign_aws_request(
                call.creds,
                &SigV4Request {
                    service: call.sigv4_service,
                    region: call.region,
                    method: "GET",
                    host: &host,
                    canonical_uri: &path,
                    canonical_query: &query,
                    payload: b"",
                },
            );
            let mut req_builder = call.client.get(&url).header("Accept", "application/json");
            for (k, v) in signed {
                req_builder = req_builder.header(k, v);
            }

            let mut resp = match req_builder.send().await {
                Ok(r) => r,
                Err(e) => {
                    last_err = redact_reqwest_error(&context, &e);
                    if attempt + 1 < MAX_THROTTLE_ATTEMPTS {
                        tokio::time::sleep(Duration::from_millis(25 * (1u64 << attempt))).await;
                        continue;
                    }
                    return Err(last_err);
                }
            };

            let status = resp.status().as_u16();
            let bytes = read_bounded_response_bytes(
                &context,
                &mut resp,
                self.config.max_body_bytes,
                cancel,
            )
            .await?;

            if !(200..300).contains(&status) {
                let err = classify_aws_http_status(call.service, call.action, status, &bytes);
                if err.is_retryable() && attempt + 1 < MAX_THROTTLE_ATTEMPTS {
                    last_err = err;
                    tokio::time::sleep(Duration::from_millis(30 * (1u64 << attempt))).await;
                    continue;
                }
                return Err(err);
            }

            return serde_json::from_slice(&bytes).map_err(|e| {
                PortError::new(
                    port_error_codes::INVALID_RESPONSE,
                    PortErrorCategory::InvalidResponse,
                    format!(
                        "AWS {}:{} non-JSON response: {e}",
                        call.service, call.action
                    ),
                    false,
                )
            });
        }

        Err(last_err)
    }

    async fn paginate_action(
        &self,
        client: &reqwest::Client,
        creds: &AwsCredentials,
        action_kind: DiscoveryAction,
        acc: &mut ExtractionAccumulator<'_>,
        partial_failures: &mut Vec<String>,
        cancel: &dyn CancellationCheck,
    ) -> Result<(), PortError> {
        let service = action_kind.service();
        let sigv4_service = action_kind.sigv4_service();
        let action = action_kind.action_name();
        let mut next_token: Option<String> = None;

        for _page_idx in 0..50 {
            let call = ServiceJsonCall {
                client,
                creds,
                service,
                sigv4_service,
                region: acc.region,
                action,
                next_token: next_token.as_deref(),
            };
            match self.call_service_json(&call, cancel).await {
                Ok(val) => {
                    acc.extract(action_kind, &val);
                    if acc.truncated {
                        return Ok(());
                    }
                    next_token = extract_next_token(&val);
                    if next_token.is_none() {
                        break;
                    }
                }
                Err(err)
                    if matches!(
                        err.category,
                        PortErrorCategory::Cancelled | PortErrorCategory::SizeLimit
                    ) =>
                {
                    return Err(err);
                }
                Err(err) if err.category == PortErrorCategory::Auth => {
                    partial_failures.push(err.message);
                    break;
                }
                Err(err) => {
                    partial_failures.push(format!("{service}:{action}: {}", err.message));
                    break;
                }
            }
        }
        Ok(())
    }
}

fn extract_next_token(val: &Value) -> Option<String> {
    val.get("NextToken")
        .or_else(|| val.get("nextToken"))
        .or_else(|| val.get("next_token"))
        .or_else(|| val.get("Marker"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

impl CloudDiscoveryPort for AwsLiveDiscoveryAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::AwsLive
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilityMatrix> {
        aws_live_capabilities()
    }

    fn discover<'a>(
        &'a self,
        request: DiscoveryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<DiscoveredGraph, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let creds = self.config.resolve_creds_async().await?;
            let client = unwrap_pooled_client(&self.client)?;
            let region = if request.region.trim().is_empty() {
                self.config.region.clone()
            } else {
                request.region.clone()
            };
            let cap = request.max_resources.clamp(1, MAX_DISCOVERED_RESOURCES);
            let started = Instant::now();

            let mut acc = ExtractionAccumulator::new(&region, cap);
            let mut partial_failures: Vec<String> = Vec::new();

            for &action_kind in DiscoveryAction::ALL {
                let service = action_kind.service();
                let action = action_kind.action_name();
                if cancel.is_cancelled() {
                    return Err(PortError::cancelled());
                }
                if started.elapsed() > TOTAL_SCAN_TIMEOUT {
                    partial_failures.push(format!(
                        "scan timeout ({}s) reached before {service}:{action}",
                        TOTAL_SCAN_TIMEOUT.as_secs()
                    ));
                    break;
                }
                if !request.requested_services.is_empty()
                    && !request
                        .requested_services
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(service))
                {
                    continue;
                }

                self.paginate_action(
                    client,
                    &creds,
                    action_kind,
                    &mut acc,
                    &mut partial_failures,
                    cancel,
                )
                .await?;
                if acc.truncated {
                    break;
                }
            }

            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let ExtractionAccumulator {
                resources,
                relations,
                truncated,
                ..
            } = acc;

            Ok(DiscoveredGraph {
                scan_id: format!("scan_aws_live_{region}_{now}"),
                target_kind: CloudTargetKind::AwsLive,
                region,
                account_alias: request
                    .account_alias
                    .or_else(|| self.config.profile.clone())
                    .or_else(|| Some("aws-live".to_string())),
                scanned_at_epoch_secs: now,
                resources,
                relations,
                partial_failures,
                truncated_at_limit: truncated,
            })
        })
    }
}
