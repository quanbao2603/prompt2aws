//! Direct resource posture extraction for Terraform `show -json` imports.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::model::{Container, Node};
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use super::posture::{apply_sg_ingress_posture, insert_clean_str, viewer_protocol_https_only};
use super::posture_companions::is_tf_posture_companion;
use crate::descriptors::by_tf_type;
use crate::model_helpers::is_placeholder_value;

/// Returns `true` for Terraform JSON resources handled as companions to another resource.
pub(crate) fn is_tf_json_companion(rtype: &str) -> bool {
    if is_tf_posture_companion(rtype) {
        return true;
    }
    by_tf_type(rtype).is_some_and(|d| d.tf_companion_skip && !d.is_bedrock_companion)
        || rtype == "aws_bedrock_model_invocation_logging_configuration"
}

pub(super) fn first_block_obj<'a>(
    vals: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Option<&'a serde_json::Map<String, Value>> {
    match vals.get(key)? {
        Value::Array(arr) => arr.first().and_then(Value::as_object),
        Value::Object(obj) => Some(obj),
        _ => None,
    }
}

pub(super) fn copy_clean_str(
    vals: &serde_json::Map<String, Value>,
    src_key: &str,
    dst_key: &str,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) -> bool {
    vals.get(src_key)
        .and_then(Value::as_str)
        .is_some_and(|raw| insert_clean_str(metadata, dst_key, raw, redactor))
}

pub(super) fn str_list_field(obj: &Value, key: &str) -> Vec<String> {
    obj.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Extracts canonical posture fields from a Terraform JSON resource's `values` object.
pub(crate) fn enrich_tf_json_resource_posture(
    rtype: &str,
    vals: &serde_json::Map<String, Value>,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    match rtype {
        "aws_db_instance" | "aws_rds_cluster" => enrich_rds_json(rtype, vals, metadata, redactor),
        "aws_s3_bucket" => enrich_s3_json(vals, metadata, redactor),
        "aws_dynamodb_table" => enrich_dynamodb_json(vals, metadata, redactor),
        "aws_kms_key" => {
            if let Some(b) = vals.get("enable_key_rotation").and_then(Value::as_bool) {
                metadata.insert("key_rotation_enabled".to_string(), json!(b));
                metadata.insert("enable_key_rotation".to_string(), json!(b));
            }
        }
        "aws_cloudwatch_log_group" => {
            if let Some(days) = vals.get("retention_in_days").and_then(Value::as_u64) {
                metadata.insert("retention_in_days".to_string(), json!(days));
            }
            copy_clean_str(vals, "kms_key_id", "kms_key_id", metadata, redactor);
        }
        "aws_lambda_function" => enrich_lambda_json(vals, metadata, redactor),
        "aws_sqs_queue" => enrich_sqs_json(vals, metadata, redactor),
        "aws_efs_file_system" => {
            if let Some(b) = vals.get("encrypted").and_then(Value::as_bool) {
                metadata.insert("encrypted".to_string(), json!(b));
            }
            copy_clean_str(vals, "kms_key_id", "kms_key_id", metadata, redactor);
        }
        "aws_ssm_parameter" => {
            copy_clean_str(vals, "type", "parameter_type", metadata, redactor);
            copy_clean_str(vals, "key_id", "kms_key_id", metadata, redactor);
        }
        "aws_cloudfront_distribution" => enrich_cloudfront_json(vals, metadata, redactor),
        "aws_security_group" => enrich_sg_json(vals, metadata),
        "aws_eks_cluster" | "aws_ecs_service" => enrich_container_workload_json(vals, metadata),
        "aws_bedrock_guardrail" => {
            if let Some(gid) = metadata
                .get("guardrail_id")
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                metadata.insert("bedrock_guardrail_id".to_string(), json!(gid));
            }
        }
        _ => {}
    }
}

fn enrich_rds_json(
    rtype: &str,
    vals: &serde_json::Map<String, Value>,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    if let Some(enc) = vals.get("storage_encrypted").and_then(Value::as_bool) {
        metadata.insert("storage_encrypted".to_string(), json!(enc));
        metadata.insert("encrypted".to_string(), json!(enc));
    }
    if let Some(days) = vals.get("backup_retention_period").and_then(Value::as_u64) {
        metadata.insert("backup_retention_period".to_string(), json!(days));
        metadata.insert("backup_retention_days".to_string(), json!(days));
    }
    if rtype == "aws_rds_cluster" && !metadata.contains_key("multi_az") {
        if let Some(azs) = vals.get("availability_zones").and_then(Value::as_array) {
            if azs.len() >= 2 {
                metadata.insert("multi_az".to_string(), json!(true));
            } else if azs.len() == 1 {
                metadata.insert("multi_az".to_string(), json!(false));
            }
        }
    }
    copy_clean_str(vals, "kms_key_id", "kms_key_id", metadata, redactor);
    copy_clean_str(vals, "instance_class", "instance_class", metadata, redactor);
}

fn enrich_s3_json(
    vals: &serde_json::Map<String, Value>,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    if let Some(sse) = first_block_obj(vals, "server_side_encryption_configuration") {
        metadata.insert("encrypted".to_string(), json!(true));
        if let Some(def) = first_block_obj(sse, "rule")
            .and_then(|r| first_block_obj(r, "apply_server_side_encryption_by_default"))
        {
            copy_clean_str(def, "kms_master_key_id", "kms_key_id", metadata, redactor);
        }
    }
    if let Some(rules) = vals.get("lifecycle_rule").and_then(Value::as_array) {
        let saw_en = rules
            .iter()
            .any(|r| r.get("enabled").and_then(Value::as_bool) == Some(true));
        let saw_dis = rules
            .iter()
            .any(|r| r.get("enabled").and_then(Value::as_bool) == Some(false));
        if saw_en {
            metadata.insert("lifecycle_enabled".to_string(), json!(true));
        } else if saw_dis {
            metadata.insert("lifecycle_enabled".to_string(), json!(false));
        }
    }
}

fn enrich_dynamodb_json(
    vals: &serde_json::Map<String, Value>,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    if let Some(b) = first_block_obj(vals, "point_in_time_recovery")
        .and_then(|p| p.get("enabled"))
        .and_then(Value::as_bool)
    {
        metadata.insert("pitr_enabled".to_string(), json!(b));
    }
    if let Some(sse) = first_block_obj(vals, "server_side_encryption") {
        if let Some(b) = sse.get("enabled").and_then(Value::as_bool) {
            metadata.insert("encrypted".to_string(), json!(b));
        }
        copy_clean_str(sse, "kms_key_arn", "kms_key_id", metadata, redactor);
    }
}

fn enrich_lambda_json(
    vals: &serde_json::Map<String, Value>,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    if let Some(dlc) = first_block_obj(vals, "dead_letter_config") {
        if copy_clean_str(
            dlc,
            "target_arn",
            "dead_letter_target_arn",
            metadata,
            redactor,
        ) {
            metadata.insert("has_dlq".to_string(), json!(true));
        }
    }
    if let Some(rce) = vals
        .get("reserved_concurrent_executions")
        .and_then(Value::as_i64)
        .filter(|&n| n >= 0)
    {
        metadata.insert(
            "reserved_concurrent_executions".to_string(),
            json!(rce as u64),
        );
    }
    copy_clean_str(vals, "kms_key_arn", "kms_key_id", metadata, redactor);
    if let Some(arch) = vals
        .get("architectures")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && !is_placeholder_value(s))
    {
        metadata.insert("architecture".to_string(), json!(arch));
    }
}

fn enrich_sqs_json(
    vals: &serde_json::Map<String, Value>,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    if copy_clean_str(vals, "kms_master_key_id", "kms_key_id", metadata, redactor) {
        metadata.insert("encrypted".to_string(), json!(true));
    }
    if let Some(b) = vals.get("sqs_managed_sse_enabled").and_then(Value::as_bool) {
        if metadata.get("encrypted") != Some(&json!(true)) {
            metadata.insert("encrypted".to_string(), json!(b));
        }
    }
    if let Some(rp) = vals.get("redrive_policy").filter(|v| !v.is_null()) {
        let mut cloned = rp.clone();
        redactor.redact_json_value(&mut cloned);
        metadata.insert("redrive_policy".to_string(), cloned);
    }
}

fn enrich_cloudfront_json(
    vals: &serde_json::Map<String, Value>,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    if let Some(origins) = vals.get("origin").and_then(Value::as_array) {
        for origin in origins {
            if let Some(oac) = origin
                .get("origin_access_control_id")
                .and_then(Value::as_str)
            {
                if insert_clean_str(metadata, "origin_access_control", oac, redactor) {
                    metadata.insert("oac_enabled".to_string(), json!(true));
                    break;
                }
            }
        }
    }
    let vpp = first_block_obj(vals, "default_cache_behavior")
        .and_then(|b| b.get("viewer_protocol_policy"))
        .or_else(|| vals.get("viewer_protocol_policy"))
        .and_then(Value::as_str);
    if let Some(https_only) = vpp.and_then(viewer_protocol_https_only) {
        metadata.insert("https_only".to_string(), json!(https_only));
    }
}

fn enrich_sg_json(vals: &serde_json::Map<String, Value>, metadata: &mut BTreeMap<String, Value>) {
    let Some(ingress) = vals.get("ingress").and_then(Value::as_array) else {
        return;
    };
    for rule in ingress {
        let mut cidrs = str_list_field(rule, "cidr_blocks");
        cidrs.extend(str_list_field(rule, "ipv6_cidr_blocks"));
        apply_sg_ingress_posture(
            metadata,
            &cidrs,
            rule.get("from_port").and_then(Value::as_u64),
            rule.get("to_port").and_then(Value::as_u64),
            rule.get("protocol").and_then(Value::as_str),
        );
    }
}

fn enrich_container_workload_json(
    vals: &serde_json::Map<String, Value>,
    metadata: &mut BTreeMap<String, Value>,
) {
    if metadata.contains_key("subnet_ids") {
        return;
    }
    let subs: Vec<String> = first_block_obj(vals, "vpc_config")
        .and_then(|v| v.get("subnet_ids"))
        .or_else(|| first_block_obj(vals, "network_configuration").and_then(|n| n.get("subnets")))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if !subs.is_empty() {
        metadata.insert("subnet_ids".to_string(), json!(subs));
    }
}

pub(super) fn resolve_json_subnet_azs(containers: &[Container], nodes: &mut [Node]) {
    let mut sub_to_az: BTreeMap<String, String> = BTreeMap::new();
    for c in containers {
        if let (Some(id), Some(az)) = (
            c.metadata.get("id").and_then(Value::as_str),
            c.metadata.get("availability_zone").and_then(Value::as_str),
        ) {
            sub_to_az.insert(id.to_string(), az.to_string());
        }
    }
    if sub_to_az.is_empty() {
        return;
    }
    for n in nodes.iter_mut() {
        if n.metadata.contains_key("az_count") {
            continue;
        }
        let Some(subs) = n.metadata.get("subnet_ids").and_then(Value::as_array) else {
            continue;
        };
        let azs: BTreeSet<&str> = subs
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|sid| sub_to_az.get(sid).map(String::as_str))
            .collect();
        if !azs.is_empty() {
            n.metadata.insert("az_count".to_string(), json!(azs.len()));
            n.metadata
                .insert("multi_az".to_string(), json!(azs.len() >= 2));
        }
    }
}
