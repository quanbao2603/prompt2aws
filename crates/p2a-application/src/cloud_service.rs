//! Pure AWS Discovery mapper, non-destructive merge, and read-only Cloud Logs use cases.
//!
//! Zero AWS SDK / HTTP / OS deps (`wasm32-unknown-unknown` clean!).

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions, LayoutResult};
use p2a_ports::{
    CancellationCheck, CloudDiscoveryPort, CloudLogsPort, CloudTargetKind, DiscoveredGraph,
    DiscoveryRequest, LogQueryRequest, LogQueryResponse, PortError, MAX_DISCOVERED_RESOURCES,
    MAX_LOG_BYTES, MAX_LOG_EVENTS,
};
use p2a_schema::catalog::CapabilityMatrix;
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitecturePage, AwsRefSource, AwsResourceRef, CatalogRef, Container, ContainerKind,
    DocumentMeta, Edge, EdgeDirection, EdgeRelation, FlowDirection, Node, NodeKind, Topology,
};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::{
    canonicalize_document, ArchitectureDocument, ValidationReport, CURRENT_SCHEMA_VERSION,
    CURRENT_SPEC_REVISION,
};
use p2a_security::Redactor;
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use crate::ApplicationError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryProvenance {
    pub scan_id: String,
    pub target_kind: CloudTargetKind,
    pub region: String,
    pub account_alias: Option<String>,
    pub catalog_content_hash: String,
    pub scanned_at_epoch_secs: u64,
    pub truncated_at_limit: bool,
    pub capabilities_snapshot: BTreeMap<String, CapabilityMatrix>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryMergeSummary {
    pub matched_existing_nodes: Vec<String>,
    pub added_nodes: Vec<String>,
    pub stale_candidates: Vec<String>,
    pub preserved_pinned_overrides: usize,
}

#[derive(Debug, Clone)]
pub struct DiscoveryPreview {
    pub provenance: DiscoveryProvenance,
    pub proposed_document: ArchitectureDocument,
    pub merge_summary: DiscoveryMergeSummary,
    pub unknown_resource_ids: Vec<String>,
    pub partial_failures: Vec<String>,
    pub validation: ValidationReport,
    pub layout_preview: Option<LayoutResult>,
    pub requires_approval: bool,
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

    let mut containers: Vec<Container> = Vec::new();
    let mut nodes: Vec<Node> = Vec::new();
    let mut edges: Vec<Edge> = Vec::new();
    let mut unknown_ids: Vec<String> = Vec::new();
    let mut res_id_to_canonical: BTreeMap<String, String> = BTreeMap::new();
    let mut used_ids: BTreeSet<String> = BTreeSet::new();

    let mut alloc_id = |prefix: &str, raw: &str| -> String {
        let base = sanitize_stable_id(prefix, raw);
        if used_ids.insert(base.clone()) {
            return base;
        }
        for i in 2usize..=10_000 {
            let cand = format!("{base}_{i}");
            if used_ids.insert(cand.clone()) {
                return cand;
            }
        }
        format!("{base}_dup")
    };

    // Level 1: AWS Cloud root container
    let cloud_id = alloc_id("aws", "cloud");
    containers.push(Container {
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
    });

    // Level 2: AWS Region container
    let region_id = alloc_id("region", &graph.region);
    containers.push(Container {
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
    });

    // Level 3: VPC containers
    let mut vpc_map: BTreeMap<String, String> = BTreeMap::new();
    for r in &graph.resources {
        if r.resource_kind == "vpc" {
            let cid = alloc_id("vpc", &r.resource_id);
            vpc_map.insert(r.resource_id.clone(), cid.clone());
            res_id_to_canonical.insert(r.resource_id.clone(), cid.clone());
            containers.push(Container {
                id: cid,
                kind: ContainerKind::Vpc,
                label: if r.name.is_empty() {
                    r.resource_id.clone()
                } else {
                    r.name.clone()
                },
                subtitle: None,
                parent: Some(region_id.clone()),
                icon_ref: None,
                border_style: None,
                metadata: BTreeMap::new(),
                iac: None,
                aws_ref: Some(AwsResourceRef {
                    arn: r.arn.clone(),
                    resource_id: Some(r.resource_id.clone()),
                    region: Some(r.region.clone()),
                    source: aws_source,
                }),
            });
        }
    }

    // Level 4: Public / Private Subnet containers (inferred from IGW route table flag)
    let mut subnet_map: BTreeMap<String, String> = BTreeMap::new();
    for r in &graph.resources {
        if r.resource_kind == "subnet" {
            let is_public = r.is_public_subnet.unwrap_or(false);
            let prefix = if is_public { "pub_sub" } else { "priv_sub" };
            let cid = alloc_id(prefix, &r.resource_id);
            let parent_vpc = r
                .vpc_id
                .as_deref()
                .and_then(|v| vpc_map.get(v).cloned())
                .unwrap_or_else(|| region_id.clone());
            subnet_map.insert(r.resource_id.clone(), cid.clone());
            res_id_to_canonical.insert(r.resource_id.clone(), cid.clone());
            containers.push(Container {
                id: cid,
                kind: if is_public {
                    ContainerKind::PublicSubnet
                } else {
                    ContainerKind::PrivateSubnet
                },
                label: if r.name.is_empty() {
                    r.resource_id.clone()
                } else {
                    r.name.clone()
                },
                subtitle: None,
                parent: Some(parent_vpc),
                icon_ref: None,
                border_style: None,
                metadata: BTreeMap::new(),
                iac: None,
                aws_ref: Some(AwsResourceRef {
                    arn: r.arn.clone(),
                    resource_id: Some(r.resource_id.clone()),
                    region: Some(r.region.clone()),
                    source: aws_source,
                }),
            });
        }
    }

    // Service & resource nodes placed at accurate AWS scope
    for r in &graph.resources {
        if r.resource_kind == "vpc" || r.resource_kind == "subnet" {
            continue;
        }
        let nid = alloc_id(&r.resource_kind, &r.resource_id);
        res_id_to_canonical.insert(r.resource_id.clone(), nid.clone());

        let resolved_entry = r
            .catalog_entry_id
            .as_deref()
            .and_then(|eid| registry.get(eid))
            .or_else(|| registry.resolve_alias(&r.resource_kind));

        let catalog_ref = match resolved_entry {
            Some(entry) => Some(CatalogRef {
                catalog_id: "aws-official".to_string(),
                entry_id: entry.id.clone(),
                kind: entry.kind,
                category: entry.category.clone(),
                slug: entry.slug.clone(),
                asset: Some(entry.asset.clone()),
                service_entry_id: entry.service_entry_id.clone(),
                aliases: Vec::new(),
                catalog_content_hash: Some(registry.catalog().content_hash.clone()),
            }),
            None => {
                unknown_ids.push(r.resource_id.clone());
                None
            }
        };

        let is_global = r.resource_kind == "cloudfront" || r.resource_kind == "route53";
        let is_regional_outside_vpc =
            matches!(r.resource_kind.as_str(), "s3" | "dynamodb" | "sqs" | "sns");

        let parent = if is_global {
            Some(cloud_id.clone())
        } else if is_regional_outside_vpc {
            Some(region_id.clone())
        } else if let Some(sub) = r.subnet_id.as_deref().and_then(|s| subnet_map.get(s)) {
            Some(sub.clone())
        } else if let Some(vpc) = r.vpc_id.as_deref().and_then(|v| vpc_map.get(v)) {
            Some(vpc.clone())
        } else {
            Some(region_id.clone())
        };

        let kind = match r.resource_kind.as_str() {
            "rds" | "aurora" | "dynamodb" | "neptune" => NodeKind::Database,
            "sqs" | "sns" => NodeKind::Queue,
            _ => NodeKind::Service,
        };

        let mut custom_data = BTreeMap::new();
        if catalog_ref.is_none() {
            custom_data.insert(
                "discovered_unknown_kind".to_string(),
                serde_json::Value::String(r.resource_kind.clone()),
            );
        }

        nodes.push(Node {
            id: nid,
            kind,
            label: if r.name.is_empty() {
                r.resource_id.clone()
            } else {
                r.name.clone()
            },
            subtitle: None,
            parent,
            catalog_ref,
            icon_ref: None,
            metadata: BTreeMap::new(),
            iac: None,
            pricing: None,
            simulation: None,
            aws_ref: Some(AwsResourceRef {
                arn: r.arn.clone(),
                resource_id: Some(r.resource_id.clone()),
                region: Some(r.region.clone()),
                source: aws_source,
            }),
            custom_data,
        });
    }

    // Map discovered runtime relations to semantic edges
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
            direction: EdgeDirection::OneWay,
            relation: Some(EdgeRelation::Traffic),
            style: None,
            iac_dependency: Some(true),
            simulation_action: None,
        });
    }

    let doc = ArchitectureDocument {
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
    };

    (canonicalize_document(&doc), unknown_ids)
}

/// Non-destructively merges a newly discovered document into an existing document:
/// - Matches existing nodes by `aws_ref.arn` or `aws_ref.resource_id` and preserves their stable IDs
///   and ALL user-pinned `layout_overrides`.
/// - NEVER auto-deletes existing nodes absent from the latest scan; records them in `stale_candidates`.
pub fn merge_discovered_into_existing(
    existing: &ArchitectureDocument,
    discovered: &ArchitectureDocument,
) -> (ArchitectureDocument, DiscoveryMergeSummary) {
    let mut merged = existing.clone();
    let mut summary = DiscoveryMergeSummary::default();

    let (Some(ex_page), Some(disc_page)) = (merged.pages.first_mut(), discovered.pages.first())
    else {
        return (merged, summary);
    };

    let mut by_key: BTreeMap<String, usize> = BTreeMap::new();
    for (idx, n) in ex_page.topology.nodes.iter().enumerate() {
        if let Some(ref aref) = n.aws_ref {
            if let Some(arn) = &aref.arn {
                by_key.insert(format!("arn:{arn}"), idx);
            }
            if let Some(rid) = &aref.resource_id {
                by_key.insert(format!("rid:{rid}"), idx);
            }
        }
    }

    let mut seen_existing_indices: BTreeSet<usize> = BTreeSet::new();
    let mut id_remap: BTreeMap<String, String> = BTreeMap::new();

    // Ensure discovered containers exist by id (without clobbering existing containers/overrides).
    let existing_cids: BTreeSet<String> = ex_page
        .topology
        .containers
        .iter()
        .map(|c| c.id.clone())
        .collect();
    for c in &disc_page.topology.containers {
        if !existing_cids.contains(&c.id) {
            ex_page.topology.containers.push(c.clone());
        }
    }

    let existing_nids: BTreeSet<String> = ex_page
        .topology
        .nodes
        .iter()
        .map(|n| n.id.clone())
        .collect();

    for dn in &disc_page.topology.nodes {
        let matched_idx = dn.aws_ref.as_ref().and_then(|aref| {
            aref.arn
                .as_ref()
                .and_then(|a| by_key.get(&format!("arn:{a}")).copied())
                .or_else(|| {
                    aref.resource_id
                        .as_ref()
                        .and_then(|r| by_key.get(&format!("rid:{r}")).copied())
                })
        });

        if let Some(idx) = matched_idx {
            seen_existing_indices.insert(idx);
            let ex_id = ex_page.topology.nodes[idx].id.clone();
            ex_page.topology.nodes[idx].label = dn.label.clone();
            ex_page.topology.nodes[idx].aws_ref = dn.aws_ref.clone();
            id_remap.insert(dn.id.clone(), ex_id.clone());
            summary.matched_existing_nodes.push(ex_id);
        } else if !existing_nids.contains(&dn.id) {
            ex_page.topology.nodes.push(dn.clone());
            id_remap.insert(dn.id.clone(), dn.id.clone());
            summary.added_nodes.push(dn.id.clone());
        }
    }

    // Record stale candidates (existing AWS-bound nodes not observed in this scan) — NEVER delete!
    for (idx, n) in ex_page.topology.nodes.iter().enumerate() {
        if n.aws_ref.is_some() && !seen_existing_indices.contains(&idx) {
            summary.stale_candidates.push(n.id.clone());
        }
    }

    summary.preserved_pinned_overrides = ex_page
        .layout_overrides
        .nodes
        .values()
        .filter(|o| o.pinned)
        .count()
        + ex_page
            .layout_overrides
            .containers
            .values()
            .filter(|o| o.pinned)
            .count();

    (canonicalize_document(&merged), summary)
}

/// Application service orchestrating read-only AWS/MiniStack Discovery and redacted Cloud Logs.
#[derive(Debug)]
pub struct CloudDiscoveryService<'a> {
    catalog: &'a CatalogRegistry,
}

impl<'a> CloudDiscoveryService<'a> {
    pub fn new(catalog: &'a CatalogRegistry) -> Self {
        Self { catalog }
    }

    /// Discovers resources via `port`, verifying declared capabilities first, mapping to canonical
    /// 4-level topology, validating, previewing layout, and ALWAYS returning `requires_approval = true`.
    pub async fn discover_preview(
        &self,
        port: &dyn CloudDiscoveryPort,
        mut request: DiscoveryRequest,
        existing_doc: Option<&ArchitectureDocument>,
        document_id: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<DiscoveryPreview, ApplicationError> {
        request.max_resources = request.max_resources.clamp(1, MAX_DISCOVERED_RESOURCES);
        let caps = port.capabilities();

        // Strictly verify requested services against the provider's honest capability matrix!
        for svc in &request.requested_services {
            let key = svc.trim().to_ascii_lowercase();
            let supported = caps.get(&key).map(|c| c.can_discover).unwrap_or(false);
            if !supported {
                return Err(ApplicationError::Port(PortError::not_supported(format!(
                    "UnsupportedCapability: provider '{}' does not support discovery for service '{svc}'",
                    port.provider_kind().as_str()
                ))));
            }
        }

        let graph = port
            .discover(request, cancel)
            .await
            .map_err(ApplicationError::Port)?;

        let (mapped_doc, unknown_resource_ids) =
            map_discovered_graph_to_document(&graph, self.catalog, document_id);

        let (proposed_document, merge_summary) = match existing_doc {
            Some(ex) => merge_discovered_into_existing(ex, &mapped_doc),
            None => {
                let added = mapped_doc
                    .pages
                    .first()
                    .map(|p| p.topology.nodes.iter().map(|n| n.id.clone()).collect())
                    .unwrap_or_default();
                (
                    mapped_doc,
                    DiscoveryMergeSummary {
                        added_nodes: added,
                        ..Default::default()
                    },
                )
            }
        };

        let validator = ArchitectureValidator::new(self.catalog);
        let validation = validator.validate(&proposed_document, ValidatorOptions::default());
        let layout_preview = if !validation.has_errors() {
            layout_page(
                &proposed_document,
                "page_main",
                &LayoutOptions::default(),
                &ApproxTextMeasurer,
                &|| cancel.is_cancelled(),
            )
            .ok()
        } else {
            None
        };

        Ok(DiscoveryPreview {
            provenance: DiscoveryProvenance {
                scan_id: graph.scan_id,
                target_kind: graph.target_kind,
                region: graph.region,
                account_alias: graph.account_alias,
                catalog_content_hash: self.catalog.catalog().content_hash.clone(),
                scanned_at_epoch_secs: graph.scanned_at_epoch_secs,
                truncated_at_limit: graph.truncated_at_limit,
                capabilities_snapshot: caps,
            },
            proposed_document,
            merge_summary,
            unknown_resource_ids,
            partial_failures: graph.partial_failures,
            validation,
            layout_preview,
            requires_approval: true,
        })
    }

    /// Reads bounded cloud logs and scrubs every event message with `p2a_security::Redactor`.
    pub async fn read_logs(
        &self,
        port: &dyn CloudLogsPort,
        mut request: LogQueryRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<LogQueryResponse, ApplicationError> {
        if !port.can_read_logs() {
            return Err(ApplicationError::Port(PortError::not_supported(format!(
                "UnsupportedCapability: provider '{}' does not support reading cloud logs",
                port.provider_kind().as_str()
            ))));
        }
        request.max_events = request.max_events.clamp(1, MAX_LOG_EVENTS);
        let mut resp = port
            .query_logs(request, cancel)
            .await
            .map_err(ApplicationError::Port)?;

        let redactor = Redactor::new();
        let mut total_bytes = 0usize;
        let mut kept = Vec::new();
        let mut redactions = 0usize;

        for mut ev in resp.events {
            let (clean_msg, rep) = redactor.redact_text(&ev.message);
            redactions += rep.redacted_count;
            ev.message = clean_msg;
            total_bytes = total_bytes.saturating_add(ev.message.len());
            if total_bytes > MAX_LOG_BYTES {
                resp.truncated = true;
                break;
            }
            kept.push(ev);
        }
        resp.events = kept;
        resp.redactions_applied = redactions;
        Ok(resp)
    }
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
