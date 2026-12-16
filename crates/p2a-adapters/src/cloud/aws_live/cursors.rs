//! Shared AWS API pagination cursor extractors reused across discoverer families.

use serde_json::Value;

pub(super) fn non_empty_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(super) fn ec2_next_token(val: &Value) -> Option<String> {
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

pub(super) fn elb_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("DescribeLoadBalancersResponse")
            .and_then(|r| r.get("DescribeLoadBalancersResult"))
            .and_then(|r| r.get("NextMarker"))
            .or_else(|| val.get("NextMarker"))
            .or_else(|| val.get("Marker")),
    )
}

pub(super) fn rds_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("DescribeDBInstancesResponse")
            .and_then(|r| r.get("DescribeDBInstancesResult"))
            .and_then(|r| r.get("Marker"))
            .or_else(|| val.get("Marker")),
    )
}

pub(super) fn elasticache_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("DescribeCacheClustersResponse")
            .and_then(|r| r.get("DescribeCacheClustersResult"))
            .and_then(|r| r.get("Marker"))
            .or_else(|| val.get("Marker")),
    )
}

pub(super) fn s3_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("ListAllMyBucketsResult")
            .and_then(|r| {
                r.get("ContinuationToken")
                    .or_else(|| r.get("NextContinuationToken"))
            })
            .or_else(|| val.get("ContinuationToken")),
    )
}

pub(super) fn cloudfront_next_token(val: &Value) -> Option<String> {
    let dl = val.get("DistributionList").unwrap_or(val);
    let is_truncated = dl
        .get("IsTruncated")
        .is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"));
    is_truncated
        .then(|| non_empty_str(dl.get("NextMarker")))
        .flatten()
}

pub(super) fn route53_next_token(val: &Value) -> Option<String> {
    let hz = val.get("ListHostedZonesResponse").unwrap_or(val);
    let is_truncated = hz
        .get("IsTruncated")
        .is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"));
    is_truncated
        .then(|| non_empty_str(hz.get("NextMarker")))
        .flatten()
}

pub(super) fn marker_next_token(val: &Value) -> Option<String> {
    non_empty_str(val.get("NextMarker").or_else(|| val.get("Marker")))
}

pub(super) fn next_marker_only(val: &Value) -> Option<String> {
    non_empty_str(val.get("NextMarker"))
}

pub(super) fn dynamodb_next_token(val: &Value) -> Option<String> {
    non_empty_str(val.get("LastEvaluatedTableName"))
}

pub(super) fn sqs_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("ListQueuesResponse")
            .and_then(|r| r.get("ListQueuesResult"))
            .and_then(|r| r.get("NextToken").or_else(|| r.get("nextToken")))
            .or_else(|| val.get("NextToken"))
            .or_else(|| val.get("nextToken")),
    )
}

pub(super) fn sns_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("ListTopicsResponse")
            .and_then(|r| r.get("ListTopicsResult"))
            .and_then(|r| r.get("NextToken").or_else(|| r.get("nextToken")))
            .or_else(|| val.get("NextToken"))
            .or_else(|| val.get("nextToken")),
    )
}

pub(super) fn pascal_or_camel_next_token(val: &Value) -> Option<String> {
    non_empty_str(
        val.get("NextToken")
            .or_else(|| val.get("nextToken"))
            .or_else(|| val.get("next_token")),
    )
}

pub(super) fn position_next_token(val: &Value) -> Option<String> {
    non_empty_str(val.get("position"))
}

pub(super) fn kms_next_token(val: &Value) -> Option<String> {
    let truncated = val.get("Truncated").and_then(Value::as_bool) == Some(true);
    truncated
        .then(|| non_empty_str(val.get("NextMarker")))
        .flatten()
}

pub(super) fn no_pagination(_val: &Value) -> Option<String> {
    None
}
