//! AWS discovery pagination loop, action error aggregation, and ELB post-pass context.

use std::time::Instant;

use p2a_ports::{AtomicCancelFlag, CancellationCheck, PortError, PortErrorCategory};
use serde_json::Value;

use crate::shared::aws_sigv4::AwsCredentials;

use super::client::{AwsLiveConfig, TOTAL_SCAN_TIMEOUT};
use super::wire::{call_action_page, PaginatedDiscovererSpec, WireContext};

fn non_empty_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

const MAX_PAGES: usize = 50;

pub(in super::super) struct ElbTargetHealthCtx<'a> {
    pub(super) config: &'a AwsLiveConfig,
    pub(super) creds: &'a AwsCredentials,
    pub(super) started: Instant,
    pub(super) sem: &'a std::sync::Arc<tokio::sync::Semaphore>,
}

pub(super) fn handle_action_error(
    service: &str,
    action: &str,
    err: PortError,
    partial_failures: &mut Vec<String>,
) -> Result<(), PortError> {
    if matches!(
        err.category,
        PortErrorCategory::Cancelled
            | PortErrorCategory::SizeLimit
            | PortErrorCategory::PolicyDenied
    ) {
        return Err(err);
    }
    if err.category == PortErrorCategory::Auth {
        partial_failures.push(err.message);
    } else {
        partial_failures.push(format!("{service}:{action}: {}", err.message));
    }
    Ok(())
}

pub(super) async fn fetch_paginated_pages(
    spec: &PaginatedDiscovererSpec,
    ctx: &WireContext<'_>,
    started: Instant,
    cancel: &AtomicCancelFlag,
) -> (Result<Vec<Value>, PortError>, Vec<String>) {
    let mut partial_failures = Vec::new();
    let mut pages = Vec::new();
    let mut next_token: Option<String> = None;

    for _ in 0..MAX_PAGES {
        if cancel.is_cancelled() {
            return (Err(PortError::cancelled()), partial_failures);
        }
        match call_action_page(ctx, spec, next_token.as_deref(), cancel).await {
            Ok(val) => {
                next_token = (spec.next_token)(&val);
                pages.push(val);
                if next_token.is_none() || started.elapsed() > TOTAL_SCAN_TIMEOUT {
                    break;
                }
            }
            Err(err) => {
                if let Err(fatal) =
                    handle_action_error(spec.service, spec.action_name, err, &mut partial_failures)
                {
                    return (Err(fatal), partial_failures);
                }
                break;
            }
        }
    }

    (Ok(pages), partial_failures)
}

pub(in super::super) fn ec2_next_token(val: &Value) -> Option<String> {
    if let Some(obj) = val.as_object() {
        for (k, v) in obj {
            if k.starts_with("Describe") && k.ends_with("Response") {
                if let Some(tok) = non_empty_str(v.get("nextToken").or_else(|| v.get("NextToken")))
                {
                    return Some(tok);
                }
            }
        }
    }
    pascal_or_camel_next_token(val)
}

pub(in super::super) fn elb_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("DescribeLoadBalancersResponse")
            .and_then(|r| r.get("DescribeLoadBalancersResult"))
            .and_then(|r| r.get("NextMarker"))
            .or_else(|| val.get("NextMarker"))
            .or_else(|| val.get("Marker")),
    )
}

pub(in super::super) fn rds_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("DescribeDBInstancesResponse")
            .and_then(|r| r.get("DescribeDBInstancesResult"))
            .and_then(|r| r.get("Marker"))
            .or_else(|| val.get("Marker")),
    )
}

pub(in super::super) fn elasticache_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("DescribeCacheClustersResponse")
            .and_then(|r| r.get("DescribeCacheClustersResult"))
            .and_then(|r| r.get("Marker"))
            .or_else(|| val.get("Marker")),
    )
}

pub(in super::super) fn s3_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("ListAllMyBucketsResult")
            .and_then(|r| {
                r.get("ContinuationToken")
                    .or_else(|| r.get("NextContinuationToken"))
            })
            .or_else(|| val.get("ContinuationToken")),
    )
}

pub(in super::super) fn cloudfront_next_token(val: &Value) -> Option<String> {
    let dl = val.get("DistributionList").unwrap_or(val);
    let is_truncated = dl
        .get("IsTruncated")
        .is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"));
    is_truncated
        .then(|| non_empty_str(dl.get("NextMarker")))
        .flatten()
}

pub(in super::super) fn route53_next_token(val: &Value) -> Option<String> {
    let hz = val.get("ListHostedZonesResponse").unwrap_or(val);
    let is_truncated = hz
        .get("IsTruncated")
        .is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"));
    is_truncated
        .then(|| non_empty_str(hz.get("NextMarker")))
        .flatten()
}

pub(in super::super) fn marker_next_token(val: &Value) -> Option<String> {
    non_empty_str(val.get("NextMarker").or_else(|| val.get("Marker")))
}

pub(in super::super) fn next_marker_only(val: &Value) -> Option<String> {
    non_empty_str(val.get("NextMarker"))
}

pub(in super::super) fn dynamodb_next_token(val: &Value) -> Option<String> {
    non_empty_str(val.get("LastEvaluatedTableName"))
}

pub(in super::super) fn sqs_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("ListQueuesResponse")
            .and_then(|r| r.get("ListQueuesResult"))
            .and_then(|r| r.get("NextToken").or_else(|| r.get("nextToken")))
            .or_else(|| val.get("NextToken"))
            .or_else(|| val.get("nextToken")),
    )
}

pub(in super::super) fn sns_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("ListTopicsResponse")
            .and_then(|r| r.get("ListTopicsResult"))
            .and_then(|r| r.get("NextToken").or_else(|| r.get("nextToken")))
            .or_else(|| val.get("NextToken"))
            .or_else(|| val.get("nextToken")),
    )
}

pub(in super::super) fn pascal_or_camel_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("NextToken")
            .or_else(|| val.get("nextToken"))
            .or_else(|| val.get("next_token")),
    )
}

pub(in super::super) fn position_next_token(val: &Value) -> Option<String> {
    non_empty_str(val.get("position"))
}

pub(in super::super) fn kms_next_token(val: &Value) -> Option<String> {
    let truncated = val.get("Truncated").and_then(Value::as_bool) == Some(true);
    truncated
        .then(|| non_empty_str(val.get("NextMarker")))
        .flatten()
}

pub(in super::super) fn no_pagination(_val: &Value) -> Option<String> {
    None
}
