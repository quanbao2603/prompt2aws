//! CloudFormation & CDK direct resource posture metadata extraction.
//!
//! Truthfulness invariant: only records explicit `true`/`false`/numeric/identifier values observed
//! in the CloudFormation template — never fabricates compliant defaults when omitted.

use std::collections::BTreeMap;

use p2a_security_core::Redactor;
use serde_json::{json, Value};

use super::edge::extract_ref_or_att;
use crate::model_helpers::is_placeholder_value;
use crate::tf_import::posture::{
    apply_sg_ingress_posture, evaluate_s3_pab_flags, insert_clean_str, viewer_protocol_https_only,
};

pub(super) fn value_as_u64(val: Option<&Value>) -> Option<u64> {
    let v = val?;
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

pub(super) fn value_as_f64(val: Option<&Value>) -> Option<f64> {
    let v = val?;
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
}

pub(super) fn cfn_str_or_ref(val: &Value, redactor: &Redactor) -> Option<String> {
    if let Some(s) = val.as_str() {
        let (safe, _) = redactor.redact_text(s.trim());
        return (!safe.is_empty() && !is_placeholder_value(&safe)).then_some(safe);
    }
    extract_ref_or_att(val)
        .filter(|s| !s.is_empty() && !is_placeholder_value(s))
        .map(str::to_string)
}

/// Applies a single CFN SecurityGroup ingress rule object onto SG container `metadata`.
pub(super) fn apply_cfn_sg_rule_obj(rule: &Value, metadata: &mut BTreeMap<String, Value>) {
    let mut cidrs = Vec::new();
    for k in ["CidrIp", "CidrIpv6"] {
        if let Some(c) = rule
            .get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            cidrs.push(c.trim().to_string());
        }
    }
    apply_sg_ingress_posture(
        metadata,
        &cidrs,
        value_as_u64(rule.get("FromPort")),
        value_as_u64(rule.get("ToPort")),
        rule.get("IpProtocol").and_then(Value::as_str),
    );
}

/// Extracts canonical posture metadata directly from a CloudFormation resource's `Properties`.
pub(super) fn enrich_cfn_posture_metadata(
    rtype: &str,
    props: &Value,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    match rtype {
        "AWS::S3::Bucket" => enrich_cfn_s3(props, metadata, redactor),
        "AWS::RDS::DBInstance" | "AWS::RDS::DBCluster" => {
            enrich_cfn_rds(rtype, props, metadata, redactor);
        }
        "AWS::DynamoDB::Table" => enrich_cfn_dynamodb(props, metadata, redactor),
        "AWS::KMS::Key" => {
            if let Some(b) = props.get("EnableKeyRotation").and_then(Value::as_bool) {
                metadata.insert("key_rotation_enabled".to_string(), json!(b));
                metadata.insert("enable_key_rotation".to_string(), json!(b));
            }
        }
        "AWS::Logs::LogGroup" => {
            if let Some(days) = value_as_u64(props.get("RetentionInDays")) {
                metadata.insert("retention_in_days".to_string(), json!(days));
            }
        }
        "AWS::Lambda::Function" => enrich_cfn_lambda(props, metadata, redactor),
        "AWS::SQS::Queue" => enrich_cfn_sqs(props, metadata, redactor),
        "AWS::EFS::FileSystem" => {
            if let Some(b) = props.get("Encrypted").and_then(Value::as_bool) {
                metadata.insert("encrypted".to_string(), json!(b));
            }
            if let Some(kms) = props.get("KmsKeyId").and_then(Value::as_str) {
                insert_clean_str(metadata, "kms_key_id", kms, redactor);
            }
        }
        "AWS::CloudFront::Distribution" => {
            let vpp = props
                .get("DistributionConfig")
                .and_then(|c| c.get("DefaultCacheBehavior"))
                .and_then(|b| b.get("ViewerProtocolPolicy"))
                .and_then(Value::as_str);
            if let Some(https_only) = vpp.and_then(viewer_protocol_https_only) {
                metadata.insert("https_only".to_string(), json!(https_only));
            }
        }
        "AWS::EC2::SecurityGroup" => {
            if let Some(ingress) = props.get("SecurityGroupIngress").and_then(Value::as_array) {
                for rule in ingress {
                    apply_cfn_sg_rule_obj(rule, metadata);
                }
            }
        }
        "AWS::EC2::Instance" => {
            if let Some(it) = props.get("InstanceType").and_then(Value::as_str) {
                insert_clean_str(metadata, "instance_type", it, redactor);
            }
        }
        _ => {}
    }
}

fn enrich_cfn_s3(props: &Value, metadata: &mut BTreeMap<String, Value>, redactor: &Redactor) {
    if let Some(pab) = props.get("PublicAccessBlockConfiguration") {
        if let Some(enabled) = evaluate_s3_pab_flags(
            pab.get("BlockPublicAcls").and_then(Value::as_bool),
            pab.get("BlockPublicPolicy").and_then(Value::as_bool),
            pab.get("IgnorePublicAcls").and_then(Value::as_bool),
            pab.get("RestrictPublicBuckets").and_then(Value::as_bool),
        ) {
            metadata.insert("public_access_block".to_string(), json!(enabled));
        }
    }
    if let Some(rules) = props
        .get("BucketEncryption")
        .and_then(|b| b.get("ServerSideEncryptionConfiguration"))
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
    {
        metadata.insert("encrypted".to_string(), json!(true));
        if let Some(kms) = rules
            .first()
            .and_then(|r| r.get("ServerSideEncryptionByDefault"))
            .and_then(|d| d.get("KMSMasterKeyID"))
            .and_then(|v| cfn_str_or_ref(v, redactor))
        {
            metadata.insert("kms_key_id".to_string(), json!(kms));
        }
    }
    if let Some(rules) = props
        .get("LifecycleConfiguration")
        .and_then(|l| l.get("Rules"))
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
    {
        let saw_en = rules.iter().any(|r| {
            r.get("Status")
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case("Enabled"))
        });
        let saw_dis = rules.iter().any(|r| {
            r.get("Status")
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case("Disabled"))
        });
        if saw_en {
            metadata.insert("lifecycle_enabled".to_string(), json!(true));
        } else if saw_dis {
            metadata.insert("lifecycle_enabled".to_string(), json!(false));
        }
    }
}

fn enrich_cfn_rds(
    rtype: &str,
    props: &Value,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    if let Some(enc) = props.get("StorageEncrypted").and_then(Value::as_bool) {
        metadata.insert("storage_encrypted".to_string(), json!(enc));
        metadata.insert("encrypted".to_string(), json!(enc));
    }
    if let Some(days) = value_as_u64(props.get("BackupRetentionPeriod")) {
        metadata.insert("backup_retention_days".to_string(), json!(days));
        metadata.insert("backup_retention_period".to_string(), json!(days));
    }
    if rtype == "AWS::RDS::DBCluster" && !metadata.contains_key("multi_az") {
        if let Some(azs) = props.get("AvailabilityZones").and_then(Value::as_array) {
            if azs.len() >= 2 {
                metadata.insert("multi_az".to_string(), json!(true));
            } else if azs.len() == 1 {
                metadata.insert("multi_az".to_string(), json!(false));
            }
        }
    }
    if let Some(kms) = props
        .get("KmsKeyId")
        .and_then(|v| cfn_str_or_ref(v, redactor))
    {
        metadata.insert("kms_key_id".to_string(), json!(kms));
    }
    if let Some(cls) = props.get("DBInstanceClass").and_then(Value::as_str) {
        insert_clean_str(metadata, "instance_class", cls, redactor);
    }
}

fn enrich_cfn_dynamodb(props: &Value, metadata: &mut BTreeMap<String, Value>, redactor: &Redactor) {
    if let Some(b) = props
        .get("PointInTimeRecoverySpecification")
        .and_then(|p| p.get("PointInTimeRecoveryEnabled"))
        .and_then(Value::as_bool)
    {
        metadata.insert("pitr_enabled".to_string(), json!(b));
    }
    if let Some(sse) = props.get("SSESpecification") {
        if let Some(b) = sse.get("SSEEnabled").and_then(Value::as_bool) {
            metadata.insert("encrypted".to_string(), json!(b));
        }
        if let Some(kms) = sse
            .get("KMSMasterKeyId")
            .and_then(|v| cfn_str_or_ref(v, redactor))
        {
            metadata.insert("kms_key_id".to_string(), json!(kms));
        }
    }
}

fn enrich_cfn_lambda(props: &Value, metadata: &mut BTreeMap<String, Value>, redactor: &Redactor) {
    if let Some(target) = props
        .get("DeadLetterConfig")
        .and_then(|d| d.get("TargetArn"))
        .and_then(|v| cfn_str_or_ref(v, redactor))
    {
        metadata.insert("dead_letter_target_arn".to_string(), json!(target));
        metadata.insert("has_dlq".to_string(), json!(true));
    }
    if let Some(rce) = props
        .get("ReservedConcurrentExecutions")
        .and_then(Value::as_i64)
        .filter(|&n| n >= 0)
    {
        metadata.insert(
            "reserved_concurrent_executions".to_string(),
            json!(rce as u64),
        );
    }
    if let Some(kms) = props
        .get("KmsKeyArn")
        .and_then(|v| cfn_str_or_ref(v, redactor))
    {
        metadata.insert("kms_key_id".to_string(), json!(kms));
    }
    if let Some(arch) = props
        .get("Architectures")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && !is_placeholder_value(s))
    {
        metadata.insert("architecture".to_string(), json!(arch));
    }
}

fn enrich_cfn_sqs(props: &Value, metadata: &mut BTreeMap<String, Value>, redactor: &Redactor) {
    if let Some(kms) = props
        .get("KmsMasterKeyId")
        .and_then(|v| cfn_str_or_ref(v, redactor))
    {
        metadata.insert("kms_key_id".to_string(), json!(kms));
        metadata.insert("encrypted".to_string(), json!(true));
    }
    if let Some(b) = props.get("SqsManagedSseEnabled").and_then(Value::as_bool) {
        if metadata.get("encrypted") != Some(&json!(true)) {
            metadata.insert("encrypted".to_string(), json!(b));
        }
    }
    if let Some(rp) = props.get("RedrivePolicy").filter(|v| !v.is_null()) {
        let mut cloned = rp.clone();
        redactor.redact_json_value(&mut cloned);
        metadata.insert("redrive_policy".to_string(), cloned);
    }
}
