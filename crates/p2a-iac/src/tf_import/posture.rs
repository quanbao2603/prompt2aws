//! Canonical posture metadata extraction helpers for Terraform HCL, Terraform JSON, and CFN.
//!
//! Truthfulness invariant: only records explicit `true`/`false`/numeric/identifier values observed
//! in source IaC — never fabricates compliant defaults when attributes are omitted.

use std::collections::BTreeMap;

use p2a_security_core::Redactor;
use serde_json::{json, Value};

use super::state::{
    extract_hcl_list, extract_hcl_nested_str, extract_hcl_nested_u64, ParsedTfResource,
};
use crate::descriptors::{by_tf_type, descriptor, AwsResourceKey};
use crate::model_helpers::is_placeholder_value;

const SG_SENSITIVE_PORTS: &[u64] = &[22, 3389, 3306, 5432, 6379, 27017];

/// Parses strictly explicit boolean literals (`true` / `false`), returning `None` for expressions.
pub(crate) fn parse_explicit_bool(raw: &str) -> Option<bool> {
    let cleaned = raw.trim().trim_end_matches(',').trim_matches('"').trim();
    if cleaned.eq_ignore_ascii_case("true") {
        Some(true)
    } else if cleaned.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

/// Evaluates S3 Block Public Access from its 4 explicit AWS flags.
/// Returns `None` when none of the 4 flags are present; `Some(true)` only when all 4 are `true`.
pub(crate) fn evaluate_s3_pab_flags(
    block_acls: Option<bool>,
    block_policy: Option<bool>,
    ignore_acls: Option<bool>,
    restrict_buckets: Option<bool>,
) -> Option<bool> {
    if block_acls.is_none()
        && block_policy.is_none()
        && ignore_acls.is_none()
        && restrict_buckets.is_none()
    {
        return None;
    }
    Some(
        block_acls == Some(true)
            && block_policy == Some(true)
            && ignore_acls == Some(true)
            && restrict_buckets == Some(true),
    )
}

/// Maps CloudFront `viewer_protocol_policy` to canonical `https_only` boolean when explicitly set.
pub(crate) fn viewer_protocol_https_only(policy: &str) -> Option<bool> {
    match policy
        .trim()
        .trim_matches('"')
        .to_ascii_lowercase()
        .as_str()
    {
        "redirect-to-https" | "https-only" => Some(true),
        "allow-all" => Some(false),
        _ => None,
    }
}

/// Normalizes API Gateway authorization / authorizer types to canonical WA values.
pub(crate) fn normalize_apigw_auth_type(raw: &str) -> Option<&'static str> {
    match raw.trim().trim_matches('"').to_ascii_uppercase().as_str() {
        "NONE" => Some("NONE"),
        "AWS_IAM" | "IAM" => Some("AWS_IAM"),
        "JWT" => Some("JWT"),
        "COGNITO" | "COGNITO_USER_POOLS" => Some("COGNITO"),
        "LAMBDA" | "REQUEST" | "TOKEN" => Some("LAMBDA"),
        "CUSTOM" => Some("CUSTOM"),
        _ => None,
    }
}

/// Records `authorizer_type`, avoiding overwriting an already-detected valid authorizer with `NONE`.
pub(crate) fn set_apigw_auth_preserving_strong(
    metadata: &mut BTreeMap<String, Value>,
    auth_type: &str,
) {
    if auth_type == "NONE"
        && metadata
            .get("authorizer_type")
            .and_then(Value::as_str)
            .is_some_and(|v| !v.eq_ignore_ascii_case("NONE") && !v.is_empty())
    {
        return;
    }
    metadata.insert("authorizer_type".to_string(), json!(auth_type));
}

/// Records observed API Gateway stage/method throttling limits, preserving explicit `0` honestly.
pub(crate) fn apply_apigw_throttle_values(
    metadata: &mut BTreeMap<String, Value>,
    rate: Option<f64>,
    burst: Option<u64>,
) {
    if let Some(r) = rate.filter(|v| v.is_finite() && *v >= 0.0) {
        metadata.insert("throttling_rate_limit".to_string(), json!(r));
        metadata.insert("throttling_enabled".to_string(), json!(r > 0.0));
    }
    if let Some(b) = burst {
        metadata.insert("throttling_burst_limit".to_string(), json!(b));
        if b == 0 {
            metadata.insert("throttling_enabled".to_string(), json!(false));
        } else if !metadata.contains_key("throttling_enabled") {
            metadata.insert("throttling_enabled".to_string(), json!(true));
        }
    }
}

/// Records Security Group ingress CIDR/port posture, prioritizing sensitive public ingress rules.
pub(crate) fn apply_sg_ingress_posture(
    metadata: &mut BTreeMap<String, Value>,
    cidrs: &[String],
    from_port: Option<u64>,
    to_port: Option<u64>,
    protocol: Option<&str>,
) {
    if cidrs.is_empty() {
        return;
    }
    let public_cidr = cidrs
        .iter()
        .find(|c| c.contains("0.0.0.0/0") || c.contains("::/0"))
        .map(String::as_str);
    let is_all_proto = protocol
        .map(|p| p.trim().trim_matches('"'))
        .is_some_and(|p| p == "-1" || p.eq_ignore_ascii_case("all"));
    let sensitive_port = match (is_all_proto, from_port) {
        (true, _) | (false, None) => None,
        (false, Some(fp)) => {
            let tp = to_port.unwrap_or(fp).max(fp);
            SG_SENSITIVE_PORTS
                .iter()
                .copied()
                .find(|&p| fp <= p && p <= tp)
        }
    };
    let is_sensitive_public =
        public_cidr.is_some() && (is_all_proto || sensitive_port.is_some() || from_port.is_none());
    let existing_is_sensitive_public = metadata
        .get("ingress_cidr")
        .and_then(Value::as_str)
        .is_some_and(|c| c.contains("0.0.0.0/0") || c.contains("::/0"))
        && match metadata.get("ingress_port").and_then(Value::as_u64) {
            Some(p) => SG_SENSITIVE_PORTS.contains(&p),
            None => true,
        };

    if is_sensitive_public {
        if let Some(pub_c) = public_cidr {
            metadata.insert("ingress_cidr".to_string(), json!(pub_c));
        }
        if let Some(sp) = sensitive_port {
            metadata.insert("ingress_port".to_string(), json!(sp));
        } else {
            metadata.remove("ingress_port");
        }
    } else if !existing_is_sensitive_public && !metadata.contains_key("ingress_cidr") {
        metadata.insert("ingress_cidr".to_string(), json!(cidrs.join(",")));
        if let Some(fp) = from_port.filter(|_| !is_all_proto) {
            metadata.insert("ingress_port".to_string(), json!(fp));
        }
    }
}

/// Extracts all brace-balanced bodies of nested HCL blocks named `block_name`.
pub(crate) fn extract_named_hcl_blocks<'a>(body: &'a str, block_name: &str) -> Vec<&'a str> {
    let mut blocks = Vec::new();
    let bytes = body.as_bytes();
    let mut pos = 0usize;
    while pos < body.len() {
        let Some(rel) = body[pos..].find(block_name) else {
            break;
        };
        let start = pos + rel;
        let prev_ok =
            start == 0 || (!bytes[start - 1].is_ascii_alphanumeric() && bytes[start - 1] != b'_');
        let after_idx = start + block_name.len();
        let next_ok = after_idx >= bytes.len()
            || (!bytes[after_idx].is_ascii_alphanumeric() && bytes[after_idx] != b'_');
        if !prev_ok || !next_ok {
            pos = after_idx;
            continue;
        }
        let rest = &body[after_idx..];
        let trimmed = rest.trim_start();
        if !trimmed.starts_with('{') {
            pos = after_idx;
            continue;
        }
        let open_offset = after_idx + (rest.len() - trimmed.len());
        if let Some(close_rel) = find_matching_brace(&body[open_offset + 1..]) {
            let inner_start = open_offset + 1;
            let inner_end = inner_start + close_rel;
            blocks.push(&body[inner_start..inner_end]);
            pos = inner_end + 1;
        } else {
            pos = open_offset + 1;
        }
    }
    blocks
}

fn find_matching_brace(slice: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_str = false;
    let mut escaped = false;
    for (idx, ch) in slice.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_str {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_str = !in_str;
            continue;
        }
        if !in_str {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
        }
    }
    None
}

pub(crate) fn insert_clean_str(
    metadata: &mut BTreeMap<String, Value>,
    key: &str,
    raw: &str,
    redactor: &Redactor,
) -> bool {
    let (safe, _) = redactor.redact_text(raw.trim().trim_matches('"'));
    if safe.is_empty() || is_placeholder_value(&safe) {
        return false;
    }
    metadata.insert(key.to_string(), json!(safe));
    true
}

/// Extracts posture metadata directly from a single Terraform HCL resource block.
pub(super) fn enrich_posture_tf_metadata(
    res: &ParsedTfResource,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    match by_tf_type(res.rtype.as_str()).map(|d| d.key) {
        Some(AwsResourceKey::DbInstance | AwsResourceKey::RdsCluster) => {
            if res.rtype == descriptor(AwsResourceKey::RdsCluster).tf_type
                && !metadata.contains_key("multi_az")
            {
                let azs = extract_hcl_list(&res.body, "availability_zones");
                if azs.len() >= 2 {
                    metadata.insert("multi_az".to_string(), json!(true));
                } else if azs.len() == 1 {
                    metadata.insert("multi_az".to_string(), json!(false));
                }
            }
            if let Some(raw_kms) = res.attrs.get("kms_key_id") {
                insert_clean_str(metadata, "kms_key_id", raw_kms, redactor);
            }
        }
        Some(AwsResourceKey::S3Bucket) => enrich_s3_inline_tf_posture(res, metadata, redactor),
        Some(AwsResourceKey::DynamoDbTable) => enrich_dynamodb_tf_posture(res, metadata, redactor),
        Some(AwsResourceKey::KmsKey) => {
            if let Some(b) = res
                .attrs
                .get("enable_key_rotation")
                .and_then(|s| parse_explicit_bool(s))
            {
                metadata.insert("key_rotation_enabled".to_string(), json!(b));
                metadata.insert("enable_key_rotation".to_string(), json!(b));
            }
        }
        Some(AwsResourceKey::LambdaFunction) => enrich_lambda_tf_posture(res, metadata, redactor),
        Some(AwsResourceKey::SqsQueue) => enrich_sqs_tf_posture(res, metadata, redactor),
        Some(AwsResourceKey::EfsFileSystem) => {
            if let Some(b) = res
                .attrs
                .get("encrypted")
                .and_then(|s| parse_explicit_bool(s))
            {
                metadata.insert("encrypted".to_string(), json!(b));
            }
            if let Some(kms) = res.attrs.get("kms_key_id") {
                insert_clean_str(metadata, "kms_key_id", kms, redactor);
            }
        }
        Some(AwsResourceKey::CloudFrontDistribution) => {
            if let Some(https_only) = extract_hcl_nested_str(&res.body, "viewer_protocol_policy")
                .and_then(|p| viewer_protocol_https_only(&p))
            {
                metadata.insert("https_only".to_string(), json!(https_only));
            }
        }
        Some(AwsResourceKey::SecurityGroup) => enrich_sg_inline_tf_posture(res, metadata),
        _ => {}
    }
}

fn enrich_s3_inline_tf_posture(
    res: &ParsedTfResource,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    for sse in extract_named_hcl_blocks(&res.body, "server_side_encryption_configuration") {
        if extract_hcl_nested_str(sse, "sse_algorithm").is_some()
            || sse.contains("apply_server_side_encryption_by_default")
        {
            metadata.insert("encrypted".to_string(), json!(true));
        }
        if let Some(kms) = extract_hcl_nested_str(sse, "kms_master_key_id") {
            insert_clean_str(metadata, "kms_key_id", &kms, redactor);
        }
    }
    let mut saw_enabled = false;
    let mut saw_disabled = false;
    for rule in extract_named_hcl_blocks(&res.body, "lifecycle_rule") {
        match extract_hcl_nested_str(rule, "enabled").and_then(|s| parse_explicit_bool(&s)) {
            Some(true) => saw_enabled = true,
            Some(false) => saw_disabled = true,
            None => {}
        }
    }
    if saw_enabled {
        metadata.insert("lifecycle_enabled".to_string(), json!(true));
    } else if saw_disabled {
        metadata.insert("lifecycle_enabled".to_string(), json!(false));
    }
}

fn enrich_dynamodb_tf_posture(
    res: &ParsedTfResource,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    for pitr in extract_named_hcl_blocks(&res.body, "point_in_time_recovery") {
        if let Some(b) =
            extract_hcl_nested_str(pitr, "enabled").and_then(|s| parse_explicit_bool(&s))
        {
            metadata.insert("pitr_enabled".to_string(), json!(b));
        }
    }
    for sse in extract_named_hcl_blocks(&res.body, "server_side_encryption") {
        if let Some(b) =
            extract_hcl_nested_str(sse, "enabled").and_then(|s| parse_explicit_bool(&s))
        {
            metadata.insert("encrypted".to_string(), json!(b));
        }
        if let Some(kms) = extract_hcl_nested_str(sse, "kms_key_arn") {
            insert_clean_str(metadata, "kms_key_id", &kms, redactor);
        }
    }
}

fn enrich_lambda_tf_posture(
    res: &ParsedTfResource,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    for dlc in extract_named_hcl_blocks(&res.body, "dead_letter_config") {
        if let Some(target) = extract_hcl_nested_str(dlc, "target_arn") {
            if insert_clean_str(metadata, "dead_letter_target_arn", &target, redactor) {
                metadata.insert("has_dlq".to_string(), json!(true));
            }
        }
    }
    if let Some(n) = res
        .attrs
        .get("reserved_concurrent_executions")
        .and_then(|raw| raw.trim().trim_matches('"').parse::<i64>().ok())
        .filter(|&n| n >= 0)
    {
        metadata.insert(
            "reserved_concurrent_executions".to_string(),
            json!(n as u64),
        );
    }
    if let Some(kms) = res.attrs.get("kms_key_arn") {
        insert_clean_str(metadata, "kms_key_id", kms, redactor);
    }
    if let Some(first) = extract_hcl_list(&res.body, "architectures")
        .first()
        .filter(|a| !is_placeholder_value(a))
    {
        metadata.insert("architecture".to_string(), json!(first));
    }
}

fn enrich_sqs_tf_posture(
    res: &ParsedTfResource,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    if let Some(kms) = res.attrs.get("kms_master_key_id") {
        if insert_clean_str(metadata, "kms_key_id", kms, redactor) {
            metadata.insert("encrypted".to_string(), json!(true));
        }
    }
    if let Some(b) = res
        .attrs
        .get("sqs_managed_sse_enabled")
        .and_then(|s| parse_explicit_bool(s))
    {
        if metadata.get("encrypted") != Some(&json!(true)) {
            metadata.insert("encrypted".to_string(), json!(b));
        }
    }
}

fn enrich_sg_inline_tf_posture(res: &ParsedTfResource, metadata: &mut BTreeMap<String, Value>) {
    metadata.remove("ingress_cidr");
    for ing in extract_named_hcl_blocks(&res.body, "ingress") {
        let mut cidrs = extract_hcl_list(ing, "cidr_blocks");
        cidrs.extend(extract_hcl_list(ing, "ipv6_cidr_blocks"));
        let fp = extract_hcl_nested_u64(ing, "from_port");
        let tp = extract_hcl_nested_u64(ing, "to_port");
        let proto = extract_hcl_nested_str(ing, "protocol");
        apply_sg_ingress_posture(metadata, &cidrs, fp, tp, proto.as_deref());
    }
    if !metadata.contains_key("ingress_cidr") {
        if let Some(raw) = res
            .attrs
            .get("ingress_cidr")
            .or_else(|| res.attrs.get("cidr_blocks"))
            .map(|s| s.trim().trim_matches('"'))
            .filter(|s| !s.is_empty())
        {
            metadata.insert("ingress_cidr".to_string(), json!(raw));
        }
    }
}
