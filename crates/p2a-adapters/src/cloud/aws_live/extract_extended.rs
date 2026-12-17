//! Extraction helpers for extended AWS application, API, security, container, and storage
//! discovery actions.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::discovery_extract::{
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

pub(super) fn extract_eventbridge_buses(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for bus in array_at(val, &[&["EventBuses"]]).into_iter().flatten() {
        let name = str_field(bus, &["Name", "name"]).unwrap_or_default();
        let arn = str_field(bus, &["Arn", "arn"]).map(str::to_string);
        if name.is_empty() && arn.is_none() {
            continue;
        }
        let id = arn.clone().unwrap_or_else(|| format!("eb:{name}"));
        let label = if name.is_empty() {
            id.rsplit('/').next().unwrap_or(&id)
        } else {
            name
        }
        .to_string();
        let mut attrs = BTreeMap::new();
        insert_str_attr(
            &mut attrs,
            "kms_key_id",
            str_field(bus, &["KmsKeyIdentifier", "kmsKeyIdentifier"]),
        );
        acc.push_ext(id, arn, ("eventbridge", "eventbridge", "bus"), label, attrs);
    }
}

pub(super) fn extract_stepfunctions_state_machines(
    acc: &mut ExtractionAccumulator<'_>,
    val: &Value,
) {
    for sm in array_at(val, &[&["stateMachines"], &["StateMachines"]])
        .into_iter()
        .flatten()
    {
        let Some(arn) = str_field(sm, &["stateMachineArn", "StateMachineArn"]) else {
            continue;
        };
        let name = str_field(sm, &["name", "Name"])
            .unwrap_or_else(|| arn.rsplit(':').next().unwrap_or(arn))
            .to_string();
        acc.push_ext(
            arn.to_string(),
            Some(arn.to_string()),
            ("stepfunctions", "sfn", "state_machine"),
            name,
            BTreeMap::new(),
        );
    }
}

pub(super) fn extract_appsync_apis(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for api in array_at(val, &[&["graphqlApis"], &["GraphqlApis"]])
        .into_iter()
        .flatten()
    {
        let id = str_field(api, &["apiId", "ApiId"]).unwrap_or_default();
        let arn = str_field(api, &["arn", "Arn"]).map(str::to_string);
        if id.is_empty() && arn.is_none() {
            continue;
        }
        let res_id = arn.clone().unwrap_or_else(|| format!("appsync:{id}"));
        let name = str_field(api, &["name", "Name"])
            .unwrap_or(if id.is_empty() { &res_id } else { id })
            .to_string();
        let mut attrs = BTreeMap::new();
        insert_str_attr(
            &mut attrs,
            "authorizer_type",
            str_field(api, &["authenticationType", "AuthenticationType"]),
        );
        if let Some(acl) = str_field(api, &["wafWebAclArn", "WafWebAclArn"]) {
            attrs.insert("waf_web_acl_id".to_string(), json!(acl));
            attrs.insert("waf_enabled".to_string(), json!(true));
        }
        acc.push_ext(
            res_id,
            arn,
            ("appsync", "appsync", "graphql_api"),
            name,
            attrs,
        );
    }
}

pub(super) fn extract_eks_clusters(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for c in array_at(val, &[&["clusters"]]).into_iter().flatten() {
        if let Some(name) = c.as_str().filter(|s| !s.is_empty()) {
            acc.push_ext(
                format!("eks:{name}"),
                None,
                ("eks", "eks", "cluster"),
                name.to_string(),
                BTreeMap::new(),
            );
        }
    }
}

pub(super) fn extract_elasticache_clusters(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    let items = values_at(
        val,
        &[
            &["CacheClusters"],
            &[
                "DescribeCacheClustersResponse",
                "DescribeCacheClustersResult",
                "CacheClusters",
                "CacheCluster",
            ],
        ],
    );
    for cluster in items {
        let Some(id) = str_field(cluster, &["CacheClusterId"]) else {
            continue;
        };
        let arn = str_field(cluster, &["ARN"]).map(str::to_string);
        let mut attrs = BTreeMap::new();
        insert_str_attr(
            &mut attrs,
            "instance_type",
            str_field(cluster, &["CacheNodeType"]),
        );
        insert_bool_attr(
            &mut attrs,
            "encrypted",
            bool_field(cluster, &["AtRestEncryptionEnabled"]),
        );
        insert_bool_attr(
            &mut attrs,
            "tls_enabled",
            bool_field(cluster, &["TransitEncryptionEnabled"]),
        );
        insert_u64_attr(
            &mut attrs,
            "node_count",
            u64_field(cluster, &["NumCacheNodes"]),
        );
        let res_id = arn.clone().unwrap_or_else(|| format!("elasticache:{id}"));
        acc.push_ext(
            res_id,
            arn,
            ("elasticache", "elasticache", "cluster"),
            id.to_string(),
            attrs,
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

pub(super) fn extract_opensearch_domains(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for dom in array_at(val, &[&["DomainNames"]]).into_iter().flatten() {
        if let Some(name) = str_field(dom, &["DomainName"]) {
            acc.push_ext(
                format!("opensearch:{name}"),
                None,
                ("opensearch", "opensearch", "domain"),
                name.to_string(),
                BTreeMap::new(),
            );
        }
    }
}
