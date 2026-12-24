//! Authoritative AWS container hierarchy, curated service metadata, quick-connect slugs, and
//! built-in container presets for `CatalogService::metadata` (`P0-8`, `P3-1`).

use std::collections::BTreeMap;

use p2a_catalog::{CatalogRegistry, CatalogServiceMetadata};
use p2a_validator::container_allowed_parent_kinds;
use serde::{Deserialize, Serialize};

/// Curated popular AWS service slugs for the Quick-Connect picker grid (`P3-1`).
const QUICK_CONNECT_SLUGS: &[&str] = &[
    "aws-lambda",
    "amazon-ec2",
    "amazon-elastic-container-service",
    "amazon-api-gateway",
    "amazon-rds",
    "amazon-dynamodb",
    "amazon-simple-storage-service",
    "amazon-simple-queue-service",
    "amazon-simple-notification-service",
    "amazon-elasticache",
    "amazon-cloudfront",
    "elastic-load-balancing",
    "amazon-route-53",
    "aws-amplify",
    "amazon-cognito",
    "aws-waf",
    "amazon-eventbridge",
    "aws-step-functions",
    "amazon-cloudwatch",
    "amazon-elastic-kubernetes-service",
    "aws-fargate",
    "aws-key-management-service",
    "aws-secrets-manager",
    "amazon-opensearch-service",
];

/// Canonical built-in AWS container/boundary preset served by `CatalogService::metadata`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuiltinContainerMeta {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub slug: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aka: Option<String>,
    pub asset: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_dark: Option<String>,
}

/// Authoritative catalog & AWS container hierarchy metadata served by `GET /api/v1/catalog/metadata`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogMetadataResponse {
    pub container_allowed_parents: BTreeMap<String, Vec<String>>,
    pub services: Vec<CatalogServiceMetadata>,
    pub quick_connect_slugs: Vec<String>,
    pub builtin_containers: Vec<BuiltinContainerMeta>,
}

/// Builds [`CatalogMetadataResponse`] from the live [`CatalogRegistry`] snapshot and
/// authoritative `p2a-validator` container hierarchy table.
pub(crate) fn build_catalog_metadata(snap: &CatalogRegistry) -> CatalogMetadataResponse {
    let container_allowed_parents = container_allowed_parent_kinds()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.into_iter().map(str::to_string).collect()))
        .collect();
    CatalogMetadataResponse {
        container_allowed_parents,
        services: snap.all_service_metadata(),
        quick_connect_slugs: QUICK_CONNECT_SLUGS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        builtin_containers: build_builtin_containers(snap),
    }
}

fn resolve_group_asset(
    snap: &CatalogRegistry,
    entry_id: &str,
    default_asset: &str,
) -> (String, Option<String>) {
    if default_asset.is_empty() {
        return (String::new(), None);
    }
    if let Some(entry) = snap.get(entry_id) {
        return (entry.asset.clone(), entry.asset_dark.clone());
    }
    (default_asset.to_string(), None)
}

struct BuiltinContainerSpec {
    id: &'static str,
    kind: &'static str,
    name: &'static str,
    slug: &'static str,
    aka: Option<&'static str>,
    default_asset: &'static str,
}

const BUILTIN_CONTAINER_SPECS: &[BuiltinContainerSpec] = &[
    BuiltinContainerSpec {
        id: "group:aws-account",
        kind: "aws_account",
        name: "AWS Account",
        slug: "aws-account",
        aka: None,
        default_asset: "icons/groups/aws-account.svg",
    },
    BuiltinContainerSpec {
        id: "group:region",
        kind: "region",
        name: "AWS Region",
        slug: "region",
        aka: None,
        default_asset: "icons/groups/region.svg",
    },
    BuiltinContainerSpec {
        id: "group:virtual-private-cloud-vpc",
        kind: "vpc",
        name: "VPC",
        slug: "virtual-private-cloud-vpc",
        aka: None,
        default_asset: "icons/groups/virtual-private-cloud-vpc.svg",
    },
    BuiltinContainerSpec {
        id: "group:availability-zone",
        kind: "availability_zone",
        name: "Availability Zone",
        slug: "availability-zone",
        aka: None,
        default_asset: "",
    },
    BuiltinContainerSpec {
        id: "group:public-subnet",
        kind: "public_subnet",
        name: "Public Subnet",
        slug: "public-subnet",
        aka: None,
        default_asset: "icons/groups/public-subnet.svg",
    },
    BuiltinContainerSpec {
        id: "group:private-subnet",
        kind: "private_subnet",
        name: "Private Subnet",
        slug: "private-subnet",
        aka: None,
        default_asset: "icons/groups/private-subnet.svg",
    },
    BuiltinContainerSpec {
        id: "group:security-group",
        kind: "security_group",
        name: "Security Group",
        slug: "security-group",
        aka: None,
        default_asset: "",
    },
    BuiltinContainerSpec {
        id: "group:auto-scaling-group",
        kind: "auto_scaling_group",
        name: "Auto Scaling Group",
        slug: "auto-scaling-group",
        aka: None,
        default_asset: "icons/groups/auto-scaling-group.svg",
    },
    BuiltinContainerSpec {
        id: "group:component-group",
        kind: "component_group",
        name: "Component Group",
        slug: "component-group",
        aka: Some("custom dashed group box"),
        default_asset: "",
    },
];

fn build_builtin_containers(snap: &CatalogRegistry) -> Vec<BuiltinContainerMeta> {
    // Official AWS icon archive names the dark-colored cloud logo (visible on light UI)
    // `aws-cloud-logo_dark.svg` and the white logo (visible on dark UI) `aws-cloud-logo.svg`.
    let (cloud_asset, cloud_asset_dark) = match snap.get("group:aws-cloud-logo") {
        Some(entry) => (
            entry
                .asset_dark
                .clone()
                .unwrap_or_else(|| entry.asset.clone()),
            Some(entry.asset.clone()),
        ),
        None => (
            "icons/groups/aws-cloud-logo_dark.svg".to_string(),
            Some("icons/groups/aws-cloud-logo.svg".to_string()),
        ),
    };

    let mut out = Vec::with_capacity(BUILTIN_CONTAINER_SPECS.len() + 1);
    out.push(BuiltinContainerMeta {
        id: "group:aws-cloud".to_string(),
        kind: "aws_cloud".to_string(),
        name: "AWS Cloud".to_string(),
        slug: "aws-cloud".to_string(),
        aka: None,
        asset: cloud_asset,
        asset_dark: cloud_asset_dark,
    });

    for spec in BUILTIN_CONTAINER_SPECS {
        let (asset, asset_dark) = resolve_group_asset(snap, spec.id, spec.default_asset);
        out.push(BuiltinContainerMeta {
            id: spec.id.to_string(),
            kind: spec.kind.to_string(),
            name: spec.name.to_string(),
            slug: spec.slug.to_string(),
            aka: spec.aka.map(str::to_string),
            asset,
            asset_dark,
        });
    }
    out
}
