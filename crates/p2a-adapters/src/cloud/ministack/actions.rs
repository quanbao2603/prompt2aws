use p2a_ports::{port_error_codes, CancellationCheck, PortError, PortErrorCategory};
use p2a_security::{OutboundNetPolicy, Redactor};
use serde_json::Value;

use crate::shared::http_transport::read_bounded_response_bytes;

const MINISTACK_DISCOVERY_MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub(super) enum MiniStackAction {
    Ec2DescribeVpcs,
    Ec2DescribeSubnets,
    Ec2DescribeInstances,
    S3ListBuckets,
    DynamoDbListTables,
    SqsListQueues,
    SnsListTopics,
    LambdaListFunctions,
    EcsListClusters,
}

impl MiniStackAction {
    pub(super) const ALL: &'static [Self] = &[
        Self::Ec2DescribeVpcs,
        Self::Ec2DescribeSubnets,
        Self::Ec2DescribeInstances,
        Self::S3ListBuckets,
        Self::DynamoDbListTables,
        Self::SqsListQueues,
        Self::SnsListTopics,
        Self::LambdaListFunctions,
        Self::EcsListClusters,
    ];

    pub(super) const fn service(self) -> &'static str {
        match self {
            Self::Ec2DescribeVpcs | Self::Ec2DescribeSubnets | Self::Ec2DescribeInstances => "ec2",
            Self::S3ListBuckets => "s3",
            Self::DynamoDbListTables => "dynamodb",
            Self::SqsListQueues => "sqs",
            Self::SnsListTopics => "sns",
            Self::LambdaListFunctions => "lambda",
            Self::EcsListClusters => "ecs",
        }
    }

    pub(super) const fn action_name(self) -> &'static str {
        match self {
            Self::Ec2DescribeVpcs => "DescribeVpcs",
            Self::Ec2DescribeSubnets => "DescribeSubnets",
            Self::Ec2DescribeInstances => "DescribeInstances",
            Self::S3ListBuckets => "ListBuckets",
            Self::DynamoDbListTables => "ListTables",
            Self::SqsListQueues => "ListQueues",
            Self::SnsListTopics => "ListTopics",
            Self::LambdaListFunctions => "ListFunctions",
            Self::EcsListClusters => "ListClusters",
        }
    }

    pub(super) fn matches_requested(self, requested: &[String]) -> bool {
        if requested.is_empty() {
            return true;
        }
        requested.iter().any(|s| match self {
            Self::Ec2DescribeVpcs => s.eq_ignore_ascii_case("ec2") || s.eq_ignore_ascii_case("vpc"),
            Self::Ec2DescribeSubnets => {
                s.eq_ignore_ascii_case("ec2") || s.eq_ignore_ascii_case("subnet")
            }
            _ => s.eq_ignore_ascii_case(self.service()),
        })
    }
}

pub(super) fn mini_err(
    code: &'static str,
    cat: PortErrorCategory,
    msg: impl Into<String>,
    retryable: bool,
) -> PortError {
    PortError::new(code, cat, msg, retryable)
}

pub(super) async fn query_action_json(
    endpoint: &str,
    policy: &OutboundNetPolicy,
    action: MiniStackAction,
    pinned_client: &reqwest::Client,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    let base = endpoint.trim().trim_end_matches('/');
    let url = format!("{base}/?Action={}", action.action_name());
    policy
        .validate_url(&url)
        .map_err(|err| PortError::policy_denied(err.to_string()))?;

    let mut resp = pinned_client
        .get(&url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| {
            let (msg, _) = Redactor::new().redact_text(&e.to_string());
            mini_err(
                port_error_codes::NETWORK_ERROR,
                PortErrorCategory::Network,
                format!(
                    "{}:{} transport error: {msg}",
                    action.service(),
                    action.action_name()
                ),
                true,
            )
        })?;

    let status = resp.status().as_u16();
    let bytes = read_bounded_response_bytes(
        "ministack",
        &mut resp,
        MINISTACK_DISCOVERY_MAX_BYTES,
        cancel,
    )
    .await?;
    if !(200..300).contains(&status) {
        let raw_snip: String = String::from_utf8_lossy(&bytes).chars().take(200).collect();
        let (safe_snip, _) = Redactor::new().redact_text(&raw_snip);
        return Err(mini_err(
            port_error_codes::NETWORK_ERROR,
            PortErrorCategory::Network,
            format!(
                "{}:{} returned HTTP {status}: {safe_snip}",
                action.service(),
                action.action_name()
            ),
            status >= 500,
        )
        .with_status(status));
    }

    serde_json::from_slice(&bytes).map_err(|e| {
        mini_err(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!(
                "{}:{} returned non-JSON response: {e}",
                action.service(),
                action.action_name()
            ),
            false,
        )
    })
}
