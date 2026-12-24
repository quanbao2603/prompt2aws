//! Open/Closed AWS resource discoverer trait, registry, and authoritative IAM action list (`S3-4`).

use std::sync::Arc;
use std::time::Instant;

use p2a_ports::{AtomicCancelFlag, BoxFuture, DiscoveredResource, PortError};
use serde_json::Value;

use super::client::TOTAL_SCAN_TIMEOUT;
use super::extract::{run_extractor, ExtractionAccumulator};
use super::pagination::{fetch_paginated_pages, ElbTargetHealthCtx};
use super::wire::WireContext;

pub(super) use super::wire::{HostStyle, JsonCursorField, PaginatedDiscovererSpec, WireProtocol};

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
    fn default_host(&self, region: &str) -> String;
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
        _cancel: &'a dyn p2a_ports::CancellationCheck,
    ) -> BoxFuture<'a, Result<(), PortError>>
    where
        'r: 'a,
    {
        Box::pin(async { Ok(()) })
    }

    #[cfg(test)]
    fn sample_payload(&self) -> Value;
}

pub(super) struct PaginatedDiscoverer(pub(super) PaginatedDiscovererSpec);

impl AwsResourceDiscoverer for PaginatedDiscoverer {
    #[cfg(test)]
    fn id(&self) -> &'static str {
        self.0.id
    }

    fn default_host(&self, region: &str) -> String {
        match self.0.host_style {
            HostStyle::GlobalFixed(host) => host.to_string(),
            HostStyle::Regional => format!("{}.{}.amazonaws.com", self.0.sigv4_service, region),
        }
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
            let (pages_res, partial_failures) =
                fetch_paginated_pages(&self.0, &ctx.wire, ctx.started, ctx.cancel).await;
            (
                pages_res.map(DiscovererFetchOutput::Pages),
                partial_failures,
            )
        })
    }

    fn extract(&self, acc: &mut ExtractionAccumulator<'_>, val: &Value) {
        run_extractor(self.0.extractor, acc, val);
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
    "rds:DescribeDBClusters",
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
