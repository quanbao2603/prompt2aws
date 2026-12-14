//! Extraction helpers for extended AWS application, API, security, container, and storage
//! discovery actions.

use std::collections::BTreeMap;

use p2a_ports::DiscoveredResource;
use serde_json::Value;

use super::discovery_extract::{array_at, str_field, values_at, ExtractionAccumulator};

fn push_ext(
    acc: &mut ExtractionAccumulator<'_>,
    id: String,
    arn: Option<String>,
    kind: &str,
    catalog_entry_id: &str,
    name: String,
    region: &str,
) {
    acc.push_resource(DiscoveredResource {
        resource_id: id,
        arn,
        resource_kind: kind.to_string(),
        catalog_entry_id: Some(catalog_entry_id.to_string()),
        name,
        region: region.to_string(),
        vpc_id: None,
        subnet_id: None,
        is_public_subnet: None,
        tags: BTreeMap::new(),
        attributes: BTreeMap::new(),
    });
}

pub(super) fn extract_apigateway_apis(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    let items = array_at(val, &[&["items"], &["Items"], &["Apis"]]);
    for api in items.into_iter().flatten() {
        let Some(id) = str_field(api, &["apiId", "ApiId", "id"]) else {
            continue;
        };
        let name = str_field(api, &["name", "Name"]).unwrap_or(id).to_string();
        let arn = Some(format!("arn:aws:apigateway:{}::/apis/{id}", acc.region));
        push_ext(
            acc,
            format!("apigw:{id}"),
            arn,
            "apigateway",
            "service:networking-content-delivery:amazon-api-gateway",
            name,
            acc.region,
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
        push_ext(
            acc,
            format!("apigw_rest:{id}"),
            arn,
            "apigateway",
            "service:networking-content-delivery:amazon-api-gateway",
            name,
            acc.region,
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
        push_ext(
            acc,
            format!("cognito:{id}"),
            arn,
            "cognito",
            "service:security-identity:amazon-cognito",
            name,
            acc.region,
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
        push_ext(
            acc,
            id,
            arn,
            "eventbridge",
            "service:application-integration:amazon-eventbridge",
            label,
            acc.region,
        );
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
        push_ext(
            acc,
            arn.to_string(),
            Some(arn.to_string()),
            "stepfunctions",
            "service:application-integration:aws-step-functions",
            name,
            acc.region,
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
        push_ext(
            acc,
            res_id,
            arn,
            "appsync",
            "service:application-integration:aws-appsync",
            name,
            acc.region,
        );
    }
}

pub(super) fn extract_eks_clusters(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for c in array_at(val, &[&["clusters"]]).into_iter().flatten() {
        if let Some(name) = c.as_str().filter(|s| !s.is_empty()) {
            push_ext(
                acc,
                format!("eks:{name}"),
                None,
                "eks",
                "service:containers:amazon-elastic-kubernetes-service",
                name.to_string(),
                acc.region,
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
        push_ext(
            acc,
            arn.clone().unwrap_or_else(|| format!("elasticache:{id}")),
            arn,
            "elasticache",
            "service:databases:amazon-elasticache",
            id.to_string(),
            acc.region,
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
        push_ext(
            acc,
            format!("route53:{id}"),
            Some(format!("arn:aws:route53:::{id}")),
            "route53",
            "service:networking-content-delivery:amazon-route-53",
            name,
            "global",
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
        push_ext(
            acc,
            arn.clone().unwrap_or_else(|| format!("wafv2:{id}")),
            arn,
            "waf",
            "service:security-identity:aws-waf",
            name,
            acc.region,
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
        push_ext(
            acc,
            arn.clone().unwrap_or_else(|| format!("kms:{id}")),
            arn,
            "kms",
            "service:security-identity:aws-key-management-service",
            id.to_string(),
            acc.region,
        );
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
        push_ext(
            acc,
            id,
            arn,
            "secretsmanager",
            "service:security-identity:aws-secrets-manager",
            label,
            acc.region,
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
        push_ext(
            acc,
            arn.clone().unwrap_or_else(|| format!("efs:{id}")),
            arn,
            "efs",
            "service:storage:amazon-efs",
            name,
            acc.region,
        );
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
        push_ext(
            acc,
            id,
            arn,
            "ecr",
            "service:containers:amazon-elastic-container-registry",
            label,
            acc.region,
        );
    }
}

pub(super) fn extract_opensearch_domains(acc: &mut ExtractionAccumulator<'_>, val: &Value) {
    for dom in array_at(val, &[&["DomainNames"]]).into_iter().flatten() {
        if let Some(name) = str_field(dom, &["DomainName"]) {
            push_ext(
                acc,
                format!("opensearch:{name}"),
                None,
                "opensearch",
                "service:analytics:amazon-opensearch-service",
                name.to_string(),
                acc.region,
            );
        }
    }
}
