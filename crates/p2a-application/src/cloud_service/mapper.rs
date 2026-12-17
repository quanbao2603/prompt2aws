//! Pure, deterministic 4-level AWS discovery mapper
//! (`AwsCloud -> Region -> VPC -> Public/Private Subnet -> Nodes`).

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_ports::{CloudTargetKind, DiscoveredGraph, DiscoveredResource, CLOUD_RESOURCE_KIND_ATTR};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitecturePage, AwsRefSource, AwsResourceRef, CatalogRef, Container, ContainerKind,
    DocumentMeta, Edge, EdgeDirection, EdgeRelation, FlowDirection, Node, Topology,
};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::{
    canonicalize_document, ArchitectureDocument, AWS_CATALOG_ID, CURRENT_SCHEMA_VERSION,
    CURRENT_SPEC_REVISION,
};
use p2a_security_core::Redactor;
use serde_json::{json, Value};

use super::catalog_lookup::{resolve_mapping_and_entry, resolve_node_kind, resolve_node_parent};

struct IdAllocator {
    used_ids: BTreeSet<String>,
}

impl IdAllocator {
    fn new() -> Self {
        Self {
            used_ids: BTreeSet::new(),
        }
    }

    fn alloc(&mut self, prefix: &str, raw: &str) -> String {
        let base = sanitize_stable_id(prefix, raw);
        if self.used_ids.insert(base.clone()) {
            return base;
        }
        for i in 2usize..=10_000 {
            let cand = format!("{base}_{i}");
            if self.used_ids.insert(cand.clone()) {
                return cand;
            }
        }
        format!("{base}_dup")
    }
}

pub(super) struct MappingScope<'a> {
    pub(super) aws_source: AwsRefSource,
    pub(super) cloud_id: String,
    pub(super) region_id: String,
    pub(super) vpc_map: BTreeMap<String, String>,
    pub(super) subnet_map: BTreeMap<String, String>,
    pub(super) res_id_to_canonical: BTreeMap<String, String>,
    pub(super) registry: &'a CatalogRegistry,
}

/// Pure, deterministic 4-level mapper (`AwsCloud -> Region -> VPC -> Public/Private Subnet -> Nodes`)
/// that never touches the network or AWS SDK (`phase-7` §2.2).
pub fn map_discovered_graph_to_document(
    graph: &DiscoveredGraph,
    registry: &CatalogRegistry,
    document_id: &str,
) -> (ArchitectureDocument, Vec<String>) {
    let aws_source = match graph.target_kind {
        CloudTargetKind::MiniStack => AwsRefSource::Ministack,
        CloudTargetKind::AwsLive | CloudTargetKind::Mock => AwsRefSource::AwsDiscovery,
    };

    let mut ids = IdAllocator::new();
    let (cloud_id, region_id, mut containers) = build_root_containers(graph, &mut ids);
    let mut scope = MappingScope {
        aws_source,
        cloud_id,
        region_id,
        vpc_map: BTreeMap::new(),
        subnet_map: BTreeMap::new(),
        res_id_to_canonical: BTreeMap::new(),
        registry,
    };

    map_vpc_containers(graph, &mut ids, &mut scope, &mut containers);
    map_subnet_containers(graph, &mut ids, &mut scope, &mut containers);

    let mut nodes: Vec<Node> = Vec::new();
    let mut unknown_ids: Vec<String> = Vec::new();
    for resource in &graph.resources {
        if resource.resource_kind == "vpc" || resource.resource_kind == "subnet" {
            continue;
        }
        let node = map_service_node(resource, &mut ids, &mut scope, &mut unknown_ids);
        nodes.push(node);
    }

    let edges = map_relations_to_edges(graph, &scope.res_id_to_canonical);
    let doc = assemble_discovered_document(graph, document_id, containers, nodes, edges);
    (canonicalize_document(&doc), unknown_ids)
}

fn build_root_containers(
    graph: &DiscoveredGraph,
    ids: &mut IdAllocator,
) -> (String, String, Vec<Container>) {
    let cloud_id = ids.alloc("aws", "cloud");
    let region_id = ids.alloc("region", &graph.region);
    let containers = vec![
        Container {
            id: cloud_id.clone(),
            kind: ContainerKind::AwsCloud,
            label: match &graph.account_alias {
                Some(alias) => format!("AWS Cloud ({alias})"),
                None => "AWS Cloud".to_string(),
            },
            subtitle: None,
            parent: None,
            icon_ref: None,
            border_style: None,
            metadata: BTreeMap::new(),
            iac: None,
            aws_ref: None,
        },
        Container {
            id: region_id.clone(),
            kind: ContainerKind::Region,
            label: format!("Region {}", graph.region),
            subtitle: None,
            parent: Some(cloud_id.clone()),
            icon_ref: None,
            border_style: None,
            metadata: BTreeMap::new(),
            iac: None,
            aws_ref: None,
        },
    ];
    (cloud_id, region_id, containers)
}

fn map_vpc_containers(
    graph: &DiscoveredGraph,
    ids: &mut IdAllocator,
    scope: &mut MappingScope<'_>,
    containers: &mut Vec<Container>,
) {
    for r in &graph.resources {
        if r.resource_kind != "vpc" {
            continue;
        }
        let cid = ids.alloc("vpc", &r.resource_id);
        scope.vpc_map.insert(r.resource_id.clone(), cid.clone());
        scope
            .res_id_to_canonical
            .insert(r.resource_id.clone(), cid.clone());
        containers.push(Container {
            id: cid,
            kind: ContainerKind::Vpc,
            label: resource_label(r),
            subtitle: None,
            parent: Some(scope.region_id.clone()),
            icon_ref: None,
            border_style: None,
            metadata: extract_forwarded_metadata(&r.attributes),
            iac: None,
            aws_ref: Some(build_aws_ref(r, scope.aws_source)),
        });
    }
}

fn map_subnet_containers(
    graph: &DiscoveredGraph,
    ids: &mut IdAllocator,
    scope: &mut MappingScope<'_>,
    containers: &mut Vec<Container>,
) {
    for r in &graph.resources {
        if r.resource_kind != "subnet" {
            continue;
        }
        let is_public = r.is_public_subnet.unwrap_or(false);
        let prefix = if is_public { "pub_sub" } else { "priv_sub" };
        let cid = ids.alloc(prefix, &r.resource_id);
        let parent_vpc = r
            .vpc_id
            .as_deref()
            .and_then(|v| scope.vpc_map.get(v).cloned())
            .unwrap_or_else(|| scope.region_id.clone());
        scope.subnet_map.insert(r.resource_id.clone(), cid.clone());
        scope
            .res_id_to_canonical
            .insert(r.resource_id.clone(), cid.clone());
        containers.push(Container {
            id: cid,
            kind: if is_public {
                ContainerKind::PublicSubnet
            } else {
                ContainerKind::PrivateSubnet
            },
            label: resource_label(r),
            subtitle: None,
            parent: Some(parent_vpc),
            icon_ref: None,
            border_style: None,
            metadata: extract_forwarded_metadata(&r.attributes),
            iac: None,
            aws_ref: Some(build_aws_ref(r, scope.aws_source)),
        });
    }
}

fn map_service_node(
    r: &DiscoveredResource,
    ids: &mut IdAllocator,
    scope: &mut MappingScope<'_>,
    unknown_ids: &mut Vec<String>,
) -> Node {
    let nid = ids.alloc(&r.resource_kind, &r.resource_id);
    scope
        .res_id_to_canonical
        .insert(r.resource_id.clone(), nid.clone());

    let (kind_mapping, resolved_entry) = resolve_mapping_and_entry(r, scope.registry);

    let catalog_ref = match resolved_entry {
        Some(entry) => Some(CatalogRef {
            catalog_id: AWS_CATALOG_ID.to_string(),
            entry_id: entry.id.clone(),
            kind: entry.kind,
            category: entry.category.clone(),
            slug: entry.slug.clone(),
            asset: Some(entry.asset.clone()),
            service_entry_id: entry.service_entry_id.clone(),
            aliases: Vec::new(),
            catalog_content_hash: Some(scope.registry.catalog().content_hash.clone()),
        }),
        None => {
            unknown_ids.push(r.resource_id.clone());
            None
        }
    };

    let parent = resolve_node_parent(r, kind_mapping, resolved_entry, scope);
    let kind = resolve_node_kind(r, kind_mapping, resolved_entry, scope.registry);

    let mut custom_data = BTreeMap::new();
    if catalog_ref.is_none() {
        custom_data.insert(
            "discovered_unknown_kind".to_string(),
            serde_json::Value::String(r.resource_kind.clone()),
        );
    }

    Node {
        id: nid,
        kind,
        label: resource_label(r),
        subtitle: None,
        parent,
        catalog_ref,
        icon_ref: None,
        metadata: extract_forwarded_metadata(&r.attributes),
        iac: None,
        pricing: None,
        simulation: None,
        aws_ref: Some(build_aws_ref(r, scope.aws_source)),
        custom_data,
    }
}

fn map_relations_to_edges(
    graph: &DiscoveredGraph,
    res_id_to_canonical: &BTreeMap<String, String>,
) -> Vec<Edge> {
    let mut edges = Vec::new();
    for (idx, rel) in graph.relations.iter().enumerate() {
        let (Some(from_id), Some(to_id)) = (
            res_id_to_canonical.get(&rel.from_resource_id),
            res_id_to_canonical.get(&rel.to_resource_id),
        ) else {
            continue;
        };
        if from_id == to_id {
            continue;
        }
        edges.push(Edge {
            id: format!("e_disc_{}", idx + 1),
            from: from_id.clone(),
            to: to_id.clone(),
            label: rel.label.clone(),
            description: None,
            direction: EdgeDirection::OneWay,
            relation: Some(EdgeRelation::Traffic),
            style: None,
            iac_dependency: Some(true),
            simulation_action: None,
        });
    }
    edges
}

fn assemble_discovered_document(
    graph: &DiscoveredGraph,
    document_id: &str,
    containers: Vec<Container>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: document_id.to_string(),
            title: format!("AWS Discovery ({})", graph.region),
            description: Some(format!(
                "Read-only discovery scan '{}' ({})",
                graph.scan_id,
                graph.target_kind.as_str()
            )),
            default_region: Some(graph.region.clone()),
            aws_account_alias: graph.account_alias.clone(),
            catalog_ref: None,
            tags: vec![
                "discovered".to_string(),
                graph.target_kind.as_str().to_string(),
            ],
        },
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: format!("AWS {}", graph.region),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology {
                containers,
                nodes,
                edges,
                annotations: Vec::new(),
            },
            layout_overrides: LayoutOverrides::default(),
            projections: Default::default(),
        }],
        profiles: DocumentProfiles::default(),
        extensions: BTreeMap::new(),
    }
}

fn resource_label(r: &DiscoveredResource) -> String {
    if r.name.is_empty() {
        r.resource_id.clone()
    } else {
        r.name.clone()
    }
}

fn build_aws_ref(r: &DiscoveredResource, source: AwsRefSource) -> AwsResourceRef {
    AwsResourceRef {
        arn: r.arn.clone(),
        resource_id: Some(r.resource_id.clone()),
        region: Some(r.region.clone()),
        source,
    }
}

const BOOL_POSTURE_KEYS: &str = concat!(
    "public_access_block|encrypted|storage_encrypted|lifecycle_enabled|multi_az|",
    "publicly_accessible|pitr_enabled|key_rotation_enabled|enable_key_rotation|has_dlq|",
    "oac_enabled|waf_enabled|https_only|tls_enabled|invocation_logging_enabled|",
    "throttling_enabled|rotation_enabled|scan_on_push|disable_execute_api_endpoint"
);
const U64_POSTURE_KEYS: &str = concat!(
    "backup_retention_days|backup_retention_period|retention_in_days|",
    "reserved_concurrent_executions|throttling_burst_limit|az_count|desired_count|",
    "memory_size|timeout|node_count|ingress_port"
);
const SECRET_KEY_PATTERNS: &str =
    "password|secret|token|private_key|credential|api_key|apikey|access_key";

fn normalize_discovered_attr(key: &str, raw: &Value) -> Value {
    if let Some(s) = raw.as_str().map(str::trim) {
        if BOOL_POSTURE_KEYS.split('|').any(|k| k == key) {
            if s.eq_ignore_ascii_case("true") {
                return json!(true);
            }
            if s.eq_ignore_ascii_case("false") {
                return json!(false);
            }
        } else if U64_POSTURE_KEYS.split('|').any(|k| k == key) {
            if let Ok(n) = s.parse::<u64>() {
                return json!(n);
            }
        } else if key == "throttling_rate_limit" {
            if let Some(n) = s.parse::<f64>().ok().filter(|n| n.is_finite()) {
                return json!(n);
            }
        }
    }
    raw.clone()
}

fn extract_forwarded_metadata(attrs: &BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    if attrs.is_empty() {
        return BTreeMap::new();
    }
    let redactor = Redactor::new();
    let mut out = BTreeMap::new();
    for (k, v) in attrs {
        let lower = k.to_ascii_lowercase();
        if k == CLOUD_RESOURCE_KIND_ATTR
            || k.starts_with('_')
            || SECRET_KEY_PATTERNS.split('|').any(|kw| lower.contains(kw))
            || v.is_null()
            || v.as_str().is_some_and(|s| s.trim().is_empty())
        {
            continue;
        }
        let mut normalized = normalize_discovered_attr(k, v);
        redactor.redact_json_value(&mut normalized);
        out.insert(k.clone(), normalized);
    }
    out
}

fn sanitize_stable_id(prefix: &str, raw: &str) -> String {
    let mut out = format!("{prefix}_");
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    out.truncate(60);
    if !out.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        out.insert(0, 'r');
    }
    out
}
