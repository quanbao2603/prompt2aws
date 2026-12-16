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
    cloud_kind: (&str, &str),
    name: String,
    region: &str,
) {
    acc.push_resource(
        DiscoveredResource {
            resource_id: id,
            arn,
            resource_kind: kind.to_string(),
            catalog_entry_id: None,
            name,
            region: region.to_string(),
            vpc_id: None,
            subnet_id: None,
            is_public_subnet: None,
            tags: BTreeMap::new(),
            attributes: BTreeMap::new(),
        }
        .with_cloud_resource_kind(cloud_kind.0, cloud_kind.1),
    );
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
            ("apigw", "api"),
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
            ("apigw", "api"),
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
            ("cognito", "user_pool"),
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
            ("eventbridge", "bus"),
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
            ("sfn", "state_machine"),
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
            ("appsync", "graphql_api"),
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
                ("eks", "cluster"),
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
            ("elasticache", "cluster"),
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
            ("route53", "hosted_zone"),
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
            ("wafv2", "web_acl"),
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
            ("kms", "key"),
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
            ("secrets_manager", "secret"),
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
            ("efs", "file_system"),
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
            ("ecr", "repository"),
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
                ("opensearch", "domain"),
                name.to_string(),
                acc.region,
            );
        }
    }
}
