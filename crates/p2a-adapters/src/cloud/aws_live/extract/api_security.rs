//! Extraction helpers for AWS API, DNS, security, and secrets discovery actions
//! (API Gateway v2/REST, Cognito, Route 53, WAFv2, KMS, Secrets Manager, EFS, ECR).

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::accumulator::{
    array_at, bool_field, f64_field, insert_bool_attr, insert_str_attr, insert_u64_attr, str_field,
    u64_field, values_at, ExtractionAccumulator,
};

pub(super) fn extract_apigateway_apis(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for api in array_at(val, &[&["items"], &["Items"], &["Apis"]])
        .into_iter()
        .flatten()
    {
        let Some(id) = str_field(api, &["apiId", "ApiId", "id"]) else {
            continue;
        };
        let name = str_field(api, &["name", "Name"]).unwrap_or(id).to_string();
        let arn = Some(format!("arn:aws:apigateway:{}::/apis/{id}", acc.region));
        let mut attrs = BTreeMap::new();
        insert_str_attr(
            &mut attrs,
            "protocol_type",
            str_field(api, &["protocolType", "ProtocolType"]),
        );
        insert_bool_attr(
            &mut attrs,
            "disable_execute_api_endpoint",
            bool_field(
                api,
                &["disableExecuteApiEndpoint", "DisableExecuteApiEndpoint"],
            ),
        );
        insert_str_attr(
            &mut attrs,
            "authorizer_type",
            str_field(api, &["authorizerType", "AuthorizerType"]),
        );
        if let Some(rate) = f64_field(api, &["throttlingRateLimit", "ThrottlingRateLimit"]) {
            attrs.insert("throttling_rate_limit".to_string(), json!(rate));
        }
        insert_u64_attr(
            &mut attrs,
            "throttling_burst_limit",
            u64_field(api, &["throttlingBurstLimit", "ThrottlingBurstLimit"]),
        );
        acc.push_ext(
            format!("apigw:{id}"),
            arn,
            ("apigateway", "apigw", "api"),
            name,
            attrs,
        );
    }
}

pub(super) fn extract_rest_apigateway_apis(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for api in array_at(val, &[&["item"], &["items"]])
        .into_iter()
        .flatten()
    {
        let Some(id) = str_field(api, &["id", "Id"]) else {
            continue;
        };
        let name = str_field(api, &["name", "Name"]).unwrap_or(id).to_string();
        let arn = Some(format!("arn:aws:apigateway:{}::/restapis/{id}", acc.region));
        let mut attrs = BTreeMap::new();
        insert_bool_attr(
            &mut attrs,
            "disable_execute_api_endpoint",
            bool_field(
                api,
                &["disableExecuteApiEndpoint", "DisableExecuteApiEndpoint"],
            ),
        );
        acc.push_ext(
            format!("apigw_rest:{id}"),
            arn,
            ("apigateway", "apigw", "api"),
            name,
            attrs,
        );
    }
}

pub(super) fn extract_cognito_user_pools(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for pool in array_at(val, &[&["UserPools"]]).into_iter().flatten() {
        let Some(id) = str_field(pool, &["Id", "id"]) else {
            continue;
        };
        let name = str_field(pool, &["Name", "name"]).unwrap_or(id).to_string();
        let arn = Some(format!("arn:aws:cognito-idp:{}::userpool/{id}", acc.region));
        acc.push_ext(
            format!("cognito:{id}"),
            arn,
            ("cognito", "cognito", "user_pool"),
            name,
            BTreeMap::new(),
        );
    }
}

pub(super) fn extract_route53_hosted_zones(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    let items = values_at(
        val,
        &[
            &["HostedZones"],
            &["ListHostedZonesResponse", "HostedZones", "HostedZone"],
        ],
    );
    for zone in items {
        let Some(id) = str_field(zone, &["Id"]) else {
            continue;
        };
        let name = str_field(zone, &["Name"])
            .unwrap_or(id)
            .trim_end_matches('.')
            .to_string();
        acc.push_ext_in_region(
            format!("route53:{id}"),
            Some(format!("arn:aws:route53:::{id}")),
            ("route53", "route53", "hosted_zone"),
            name,
            "global",
            BTreeMap::new(),
        );
    }
}

pub(super) fn extract_wafv2_web_acls(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for acl in array_at(val, &[&["WebACLs"]]).into_iter().flatten() {
        let id = str_field(acl, &["Id"]).unwrap_or_default();
        let arn = str_field(acl, &["ARN"]).map(str::to_string);
        if id.is_empty() && arn.is_none() {
            continue;
        }
        let name = str_field(acl, &["Name"]).unwrap_or(id).to_string();
        let res_id = arn.clone().unwrap_or_else(|| format!("wafv2:{id}"));
        acc.push_ext(
            res_id,
            arn,
            ("waf", "wafv2", "web_acl"),
            name,
            BTreeMap::new(),
        );
    }
}

pub(super) fn extract_kms_keys(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for key in array_at(val, &[&["Keys"]]).into_iter().flatten() {
        let id = str_field(key, &["KeyId"]).unwrap_or_default();
        let arn = str_field(key, &["KeyArn"]).map(str::to_string);
        if id.is_empty() && arn.is_none() {
            continue;
        }
        let mut attrs = BTreeMap::new();
        if let Some(rot) = bool_field(key, &["KeyRotationEnabled", "EnableKeyRotation"]) {
            attrs.insert("key_rotation_enabled".to_string(), json!(rot));
            attrs.insert("enable_key_rotation".to_string(), json!(rot));
        }
        let res_id = arn.clone().unwrap_or_else(|| format!("kms:{id}"));
        acc.push_ext(res_id, arn, ("kms", "kms", "key"), id.to_string(), attrs);
    }
}

pub(super) fn extract_secrets_manager_secrets(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for sec in array_at(val, &[&["SecretList"]]).into_iter().flatten() {
        let arn = str_field(sec, &["ARN"]).map(str::to_string);
        let name = str_field(sec, &["Name"]).unwrap_or_default();
        if name.is_empty() && arn.is_none() {
            continue;
        }
        let id = arn.clone().unwrap_or_else(|| format!("secret:{name}"));
        let label = if name.is_empty() { &id } else { name }.to_string();
        let mut attrs = BTreeMap::new();
        insert_str_attr(&mut attrs, "kms_key_id", str_field(sec, &["KmsKeyId"]));
        insert_bool_attr(
            &mut attrs,
            "rotation_enabled",
            bool_field(sec, &["RotationEnabled"]),
        );
        acc.push_ext(
            id,
            arn,
            ("secretsmanager", "secrets_manager", "secret"),
            label,
            attrs,
        );
    }
}

pub(super) fn extract_efs_file_systems(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for fs_val in array_at(val, &[&["FileSystems"]]).into_iter().flatten() {
        let id = str_field(fs_val, &["FileSystemId"]).unwrap_or_default();
        let arn = str_field(fs_val, &["FileSystemArn"]).map(str::to_string);
        if id.is_empty() && arn.is_none() {
            continue;
        }
        let name = str_field(fs_val, &["Name"]).unwrap_or(id).to_string();
        let mut attrs = BTreeMap::new();
        insert_bool_attr(&mut attrs, "encrypted", bool_field(fs_val, &["Encrypted"]));
        insert_str_attr(&mut attrs, "kms_key_id", str_field(fs_val, &["KmsKeyId"]));
        let res_id = arn.clone().unwrap_or_else(|| format!("efs:{id}"));
        acc.push_ext(res_id, arn, ("efs", "efs", "file_system"), name, attrs);
    }
}

pub(super) fn extract_ecr_repositories(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for repo in array_at(val, &[&["repositories"]]).into_iter().flatten() {
        let name = str_field(repo, &["repositoryName"]).unwrap_or_default();
        let arn = str_field(repo, &["repositoryArn"]).map(str::to_string);
        if name.is_empty() && arn.is_none() {
            continue;
        }
        let id = arn.clone().unwrap_or_else(|| format!("ecr:{name}"));
        let label = if name.is_empty() { &id } else { name }.to_string();
        let mut attrs = BTreeMap::new();
        if let Some(enc) = repo.get("encryptionConfiguration") {
            if str_field(enc, &["encryptionType"]).is_some() {
                attrs.insert("encrypted".to_string(), json!(true));
            }
            insert_str_attr(&mut attrs, "kms_key_id", str_field(enc, &["kmsKey"]));
        }
        if let Some(scan) = repo.get("imageScanningConfiguration") {
            insert_bool_attr(
                &mut attrs,
                "scan_on_push",
                bool_field(scan, &["scanOnPush"]),
            );
        }
        acc.push_ext(id, arn, ("ecr", "ecr", "repository"), label, attrs);
    }
}
