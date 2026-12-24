//! Catalog SSOT resolution for discovered AWS resources (`S3-1`).
//!
//! Resolves canonical `(service, kind)` pairs, legacy explicit `catalog_entry_id`,
//! `NodeKind`, and `CloudPlacementHint` exclusively through `p2a-catalog`.

use p2a_catalog::{
    CatalogRegistry, CloudPlacementHint, CloudResourceMapping, ResolvedRule, ServiceRole,
};
use p2a_ports::DiscoveredResource;
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::model::{AwsRefSource, NodeKind};
use p2a_schema::AwsScope;

pub(super) struct MappingScope<'a> {
    pub(super) aws_source: AwsRefSource,
    pub(super) cloud_id: String,
    pub(super) region_id: String,
    pub(super) vpc_map: std::collections::BTreeMap<String, String>,
    pub(super) subnet_map: std::collections::BTreeMap<String, String>,
    pub(super) res_id_to_canonical: std::collections::BTreeMap<String, String>,
    pub(super) registry: &'a CatalogRegistry,
}

pub(super) fn resolve_mapping_and_entry<'a>(
    r: &DiscoveredResource,
    registry: &'a CatalogRegistry,
) -> (
    Option<&'a CloudResourceMapping>,
    Option<&'a CatalogIconEntry>,
) {
    let cloud_kind = r.cloud_resource_kind();
    let kind_mapping = cloud_kind
        .as_ref()
        .and_then(|ck| registry.resolve_cloud_resource_kind(&ck.service, &ck.kind));
    let resolved_entry = if let Some(eid) = r.catalog_entry_id.as_deref() {
        registry.get(eid)
    } else if let Some(mapping) = kind_mapping {
        registry.get(&mapping.entry_id)
    } else if let Some(ck) = cloud_kind.as_ref() {
        registry
            .descriptor(&ck.service)
            .and_then(|d| d.entry_id.as_deref())
            .and_then(|eid| registry.get(eid))
            .or_else(|| registry.resolve_alias(&ck.service))
            .or_else(|| registry.resolve_alias(&r.resource_kind))
    } else {
        registry
            .resolve_cloud_resource_by_kind(&r.resource_kind)
            .and_then(|m| registry.get(&m.entry_id))
            .or_else(|| {
                registry
                    .descriptor(&r.resource_kind)
                    .and_then(|d| d.entry_id.as_deref())
                    .and_then(|eid| registry.get(eid))
            })
            .or_else(|| registry.resolve_alias(&r.resource_kind))
    };
    (kind_mapping, resolved_entry)
}

pub(super) fn resolve_node_kind(
    r: &DiscoveredResource,
    kind_mapping: Option<&CloudResourceMapping>,
    resolved_entry: Option<&CatalogIconEntry>,
    registry: &CatalogRegistry,
) -> NodeKind {
    if let Some(mapping) = kind_mapping {
        return mapping.node_kind.clone();
    }
    if let Some(desc) = resolved_entry
        .and_then(|e| registry.descriptor(&e.id))
        .or_else(|| registry.descriptor(&r.resource_kind))
    {
        if desc.is_database
            || matches!(
                desc.service_role,
                ServiceRole::Database | ServiceRole::Cache
            )
        {
            return NodeKind::Database;
        }
        if matches!(
            desc.service_role,
            ServiceRole::Queue | ServiceRole::Notification
        ) {
            return NodeKind::Queue;
        }
        return NodeKind::Service;
    }
    if let Some(mapping) = registry.resolve_cloud_resource_by_kind(&r.resource_kind) {
        return mapping.node_kind.clone();
    }
    NodeKind::Service
}

fn placement_from_rule(rule: ResolvedRule<'_>, r: &DiscoveredResource) -> CloudPlacementHint {
    match rule.scope() {
        AwsScope::Global | AwsScope::External => CloudPlacementHint::Cloud,
        AwsScope::Vpc | AwsScope::Az | AwsScope::Subnet => CloudPlacementHint::SubnetOrVpc,
        AwsScope::Regional => {
            let allows_vpc = match rule {
                ResolvedRule::Curated(c) => c
                    .contextual_parent_kinds
                    .iter()
                    .chain(&c.allowed_parent_kinds)
                    .any(|k| {
                        matches!(
                            k.as_str(),
                            "vpc" | "public_subnet" | "private_subnet" | "availability_zone" | "az"
                        )
                    }),
                ResolvedRule::Fallback(_) => true,
            };
            if allows_vpc && (r.subnet_id.is_some() || r.vpc_id.is_some()) {
                CloudPlacementHint::SubnetOrVpc
            } else {
                CloudPlacementHint::Region
            }
        }
    }
}

pub(super) fn resolve_node_parent(
    r: &DiscoveredResource,
    kind_mapping: Option<&CloudResourceMapping>,
    resolved_entry: Option<&CatalogIconEntry>,
    scope: &MappingScope<'_>,
) -> Option<String> {
    let placement = if let Some(mapping) = kind_mapping {
        mapping.placement
    } else if let Some(entry) = resolved_entry {
        placement_from_rule(scope.registry.rule_for(&entry.id), r)
    } else if let Some(mapping) = scope
        .registry
        .resolve_cloud_resource_by_kind(&r.resource_kind)
    {
        mapping.placement
    } else {
        CloudPlacementHint::SubnetOrVpc
    };

    match placement {
        CloudPlacementHint::Cloud => Some(scope.cloud_id.clone()),
        CloudPlacementHint::Region => Some(scope.region_id.clone()),
        CloudPlacementHint::SubnetOrVpc => {
            if let Some(sub) = r.subnet_id.as_deref().and_then(|s| scope.subnet_map.get(s)) {
                Some(sub.clone())
            } else if let Some(vpc) = r.vpc_id.as_deref().and_then(|v| scope.vpc_map.get(v)) {
                Some(vpc.clone())
            } else {
                Some(scope.region_id.clone())
            }
        }
    }
}
