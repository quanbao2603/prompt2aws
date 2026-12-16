//! Open/Closed AWS resource discoverer trait, wire protocol descriptors, registry,
//! and authoritative IAM policy action list (`DISCOVERY_IAM_ACTIONS`, `S3-4`).

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use p2a_ports::{AtomicCancelFlag, BoxFuture, CancellationCheck, DiscoveredResource, PortError};
use serde_json::Value;

use super::client::TOTAL_SCAN_TIMEOUT;
use super::discovery::{fetch_paginated_pages, ElbTargetHealthCtx};
use super::discovery_extract::ExtractionAccumulator;
use super::family_extended::register_extended_discoverers;
use super::family_network::register_network_discoverers;
use super::family_services::register_service_discoverers;
use super::wire::WireContext;

/// Wire protocol family and endpoint metadata for an AWS discovery call.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HostStyle {
    Regional,
    GlobalFixed(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum JsonCursorField {
    None,
    ExclusiveStartTableName,
    CognitoNextToken,
    PascalNextToken,
    CamelNextToken,
    WafNextMarker,
    KmsMarker,
}

impl JsonCursorField {
    pub(super) fn build_payload(self, default_body: &str, next_token: Option<&str>) -> String {
        let Some(tok) = next_token else {
            return default_body.to_string();
        };
        let escaped = Value::String(tok.to_string()).to_string();
        match self {
            Self::None => default_body.to_string(),
            Self::ExclusiveStartTableName => {
                format!("{{\"ExclusiveStartTableName\":{escaped}}}")
            }
            Self::CognitoNextToken => {
                format!("{{\"MaxResults\":60,\"NextToken\":{escaped}}}")
            }
            Self::PascalNextToken => format!("{{\"NextToken\":{escaped}}}"),
            Self::CamelNextToken => format!("{{\"nextToken\":{escaped}}}"),
            Self::WafNextMarker => {
                format!("{{\"Scope\":\"REGIONAL\",\"NextMarker\":{escaped}}}")
            }
            Self::KmsMarker => format!("{{\"Marker\":{escaped}}}"),
        }
    }
}

pub(super) enum DiscovererFetchOutput {
    Pages(Vec<Value>),
    Resources(Vec<DiscoveredResource>),
}

pub(super) struct DiscovererTaskResult {
    pub(super) idx: usize,
    pub(super) discoverer: Arc<dyn AwsResourceDiscoverer>,
    pub(super) output: Result<DiscovererFetchOutput, PortError>,
    pub(super) partial_failures: Vec<String>,
}

pub(super) struct DiscovererFetchContext<'a> {
    pub(super) wire: WireContext<'a>,
    pub(super) cap: usize,
    pub(super) started: Instant,
    pub(super) cancel: &'a AtomicCancelFlag,
}

/// Open/Closed trait encapsulating discovery execution, pagination, response extraction,
/// capability aliases, and IAM metadata for a single AWS resource discoverer (`S3-4`).
pub(super) trait AwsResourceDiscoverer: Send + Sync {
    #[cfg(test)]
    fn id(&self) -> &'static str;
    fn service(&self) -> &'static str;
    fn sigv4_service(&self) -> &'static str;
    fn sigv4_region<'r>(&self, request_region: &'r str) -> &'r str;
    fn default_host(&self, region: &str) -> String;
    fn action_name(&self) -> &'static str;
    #[cfg(test)]
    fn iam_actions(&self) -> &'static [&'static str];
    #[cfg(test)]
    fn capability_keys(&self) -> &'static [&'static str];
    fn matches_requested(&self, requested_trimmed: &str) -> bool;

    fn is_post_pass(&self) -> bool {
        false
    }

    fn fetch_pages<'a>(
        &'a self,
        ctx: DiscovererFetchContext<'a>,
    ) -> BoxFuture<'a, (Result<DiscovererFetchOutput, PortError>, Vec<String>)>;

    fn extract(&self, acc: &mut ExtractionAccumulator<'_>, val: &Value);

    fn run_post_pass<'a, 'r>(
        &'a self,
        _health_ctx: ElbTargetHealthCtx<'a>,
        _acc: &'a mut ExtractionAccumulator<'r>,
        _partial_failures: &'a mut Vec<String>,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<(), PortError>>
    where
        'r: 'a,
    {
        Box::pin(async { Ok(()) })
    }

    #[cfg(test)]
    fn sample_payload(&self) -> Value;
}

/// Declarative configuration for a standard single-endpoint paginated AWS discoverer.
#[derive(Clone, Copy)]
pub(super) struct PaginatedDiscovererSpec {
    #[cfg(test)]
    pub(super) id: &'static str,
    pub(super) service: &'static str,
    pub(super) sigv4_service: &'static str,
    pub(super) host_style: HostStyle,
    pub(super) is_global_us_east_1: bool,
    pub(super) action_name: &'static str,
    pub(super) protocol: WireProtocol,
    pub(super) cursor_param_key: &'static str,
    pub(super) json_cursor: JsonCursorField,
    #[cfg(test)]
    pub(super) iam_actions: &'static [&'static str],
    pub(super) aliases: &'static [&'static str],
    #[cfg(test)]
    pub(super) capability_keys: &'static [&'static str],
    pub(super) next_token: fn(&Value) -> Option<String>,
    pub(super) extractor: fn(&mut ExtractionAccumulator<'_>, &Value),
    #[cfg(test)]
    pub(super) sample_payload: fn() -> Value,
}

pub(super) struct PaginatedDiscoverer(pub(super) PaginatedDiscovererSpec);

impl PaginatedDiscoverer {
    pub(super) fn spec(&self) -> &PaginatedDiscovererSpec {
        &self.0
    }
}

impl AwsResourceDiscoverer for PaginatedDiscoverer {
    #[cfg(test)]
    fn id(&self) -> &'static str {
        self.0.id
    }

    fn service(&self) -> &'static str {
        self.0.service
    }

    fn sigv4_service(&self) -> &'static str {
        self.0.sigv4_service
    }

    fn sigv4_region<'r>(&self, request_region: &'r str) -> &'r str {
        if self.0.is_global_us_east_1 {
            "us-east-1"
        } else {
            request_region
        }
    }

    fn default_host(&self, region: &str) -> String {
        match self.0.host_style {
            HostStyle::GlobalFixed(host) => host.to_string(),
            HostStyle::Regional => format!("{}.{}.amazonaws.com", self.0.sigv4_service, region),
        }
    }

    fn action_name(&self) -> &'static str {
        self.0.action_name
    }

    #[cfg(test)]
    fn iam_actions(&self) -> &'static [&'static str] {
        self.0.iam_actions
    }

    #[cfg(test)]
    fn capability_keys(&self) -> &'static [&'static str] {
        self.0.capability_keys
    }

    fn matches_requested(&self, requested_trimmed: &str) -> bool {
        self.0.service.eq_ignore_ascii_case(requested_trimmed)
            || self
                .0
                .aliases
                .iter()
                .any(|a| requested_trimmed.eq_ignore_ascii_case(a))
    }

    fn fetch_pages<'a>(
        &'a self,
        ctx: DiscovererFetchContext<'a>,
    ) -> BoxFuture<'a, (Result<DiscovererFetchOutput, PortError>, Vec<String>)> {
        Box::pin(async move {
            if ctx.started.elapsed() > TOTAL_SCAN_TIMEOUT {
                return (
                    Ok(DiscovererFetchOutput::Pages(Vec::new())),
                    vec![format!(
                        "scan timeout ({}s) reached before {}:{}",
                        TOTAL_SCAN_TIMEOUT.as_secs(),
                        self.0.service,
                        self.0.action_name
                    )],
                );
            }
            fetch_paginated_pages(self, &ctx.wire, ctx.started, ctx.cancel).await
        })
    }

    fn extract(&self, acc: &mut ExtractionAccumulator<'_>, val: &Value) {
        (self.0.extractor)(acc, val);
    }

    #[cfg(test)]
    fn sample_payload(&self) -> Value {
        (self.0.sample_payload)()
    }
}

/// Open/Closed registry of AWS resource discoverers powering `AwsLiveDiscoveryAdapter` (`S3-4`).
#[derive(Default)]
pub(super) struct AwsDiscovererRegistry {
    discoverers: Vec<Arc<dyn AwsResourceDiscoverer>>,
}

impl AwsDiscovererRegistry {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn register(&mut self, discoverer: Arc<dyn AwsResourceDiscoverer>) -> &mut Self {
        self.discoverers.push(discoverer);
        self
    }

    pub(super) fn all(&self) -> &[Arc<dyn AwsResourceDiscoverer>] {
        &self.discoverers
    }

    #[cfg(test)]
    pub(super) fn capability_keys(&self) -> std::collections::BTreeSet<&'static str> {
        self.discoverers
            .iter()
            .flat_map(|d| d.capability_keys().iter().copied())
            .collect()
    }

    pub(super) fn default_registry() -> &'static Self {
        static REGISTRY: OnceLock<AwsDiscovererRegistry> = OnceLock::new();
        REGISTRY.get_or_init(Self::with_builtin_discoverers)
    }

    pub(super) fn with_builtin_discoverers() -> Self {
        let mut reg = Self::new();
        register_network_discoverers(&mut reg);
        register_service_discoverers(&mut reg);
        register_extended_discoverers(&mut reg);
        reg
    }
}

/// Complete, authoritative list of strictly Read-Only IAM actions required by `aws-live`
/// discovery, CloudWatch Logs (`FilterLogEvents`), and Pricing (`GetProducts`).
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
    "eks:ListClusters",
    "elasticache:DescribeCacheClusters",
    "route53:ListHostedZones",
    "wafv2:ListWebACLs",
    "kms:ListKeys",
    "secretsmanager:ListSecrets",
    "elasticfilesystem:DescribeFileSystems",
    "ecr:DescribeRepositories",
    "es:ListDomainNames",
    "logs:FilterLogEvents",
    "pricing:GetProducts",
];
