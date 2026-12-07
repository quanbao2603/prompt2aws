//! Pure offline Terraform HCL source importer (`ECA-4`, §6 C1).
//!
//! Parses Terraform `.tf` files into a canonical preview `ArchitectureDocument` with stable
//! Terraform-address identities (`tf:<type>.<name>`), catalog mapping across all 17 core AWS
//! resource types, and opaque preservation (`IAC_UNKNOWN_RESOURCE`) for unrecognized types.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, Container, ContainerKind, DocumentMeta, Edge,
    EdgeDirection, EdgeRelation, FlowDirection, Node, NodeKind, Topology,
};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::projection::PageProjections;
use p2a_security_core::Redactor;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::hcl_validate::{parse_hcl_blocks, validate_hcl_files, HclValidationReport};
use crate::mapping::{
    build_imported_container, build_imported_node, build_root_cloud_container, ImportedNodeSpec,
};
use crate::IacWarning;

/// Preview output returned by Terraform HCL, Terraform JSON, and CloudFormation/CDK importers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IacImportPreview {
    pub source_kind: String,
    pub source_id: String,
    pub document: ArchitectureDocument,
    pub mapped_count: usize,
    pub unknown_resources: Vec<OpaqueIacResource>,
    pub warnings: Vec<IacWarning>,
    pub validation: Option<HclValidationReport>,
    pub requires_approval: bool,
}

/// Raw/opaque representation of an IaC resource that could not be mapped without guessing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OpaqueIacResource {
    pub address: String,
    pub resource_type: String,
    pub raw_summary: String,
}

/// Maps a Terraform `aws_*` resource type to either a container kind or a `(slug, entry_id, category, NodeKind)`.
pub(crate) enum TfMapping {
    Container(ContainerKind),
    Node {
        slug: &'static str,
        entry_id: &'static str,
        category: &'static str,
        kind: NodeKind,
    },
}

const TF_NODE_MAPPINGS: &[(&str, &str, &str, &str, NodeKind)] = &[
    (
        "aws_instance",
        "amazon-ec2",
        "service:compute:amazon-ec2",
        "compute",
        NodeKind::Service,
    ),
    (
        "aws_lb",
        "elastic-load-balancing",
        "service:networking-content-delivery:elastic-load-balancing",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "aws_alb",
        "elastic-load-balancing",
        "service:networking-content-delivery:elastic-load-balancing",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "aws_lb_target_group",
        "elastic-load-balancing",
        "service:networking-content-delivery:elastic-load-balancing",
        "networking-content-delivery",
        NodeKind::Resource,
    ),
    (
        "aws_db_instance",
        "amazon-rds",
        "service:database:amazon-rds",
        "database",
        NodeKind::Database,
    ),
    (
        "aws_dynamodb_table",
        "amazon-dynamodb",
        "service:database:amazon-dynamodb",
        "database",
        NodeKind::Database,
    ),
    (
        "aws_s3_bucket",
        "amazon-simple-storage-service",
        "service:storage:amazon-simple-storage-service",
        "storage",
        NodeKind::Service,
    ),
    (
        "aws_lambda_function",
        "aws-lambda",
        "service:compute:aws-lambda",
        "compute",
        NodeKind::Service,
    ),
    (
        "aws_ecs_cluster",
        "amazon-elastic-container-service",
        "service:containers:amazon-elastic-container-service",
        "containers",
        NodeKind::Service,
    ),
    (
        "aws_ecs_service",
        "amazon-elastic-container-service",
        "service:containers:amazon-elastic-container-service",
        "containers",
        NodeKind::Service,
    ),
    (
        "aws_sqs_queue",
        "amazon-simple-queue-service",
        "service:app-integration:amazon-simple-queue-service",
        "app-integration",
        NodeKind::Queue,
    ),
    (
        "aws_sns_topic",
        "amazon-simple-notification-service",
        "service:app-integration:amazon-simple-notification-service",
        "app-integration",
        NodeKind::Queue,
    ),
    (
        "aws_cloudfront_distribution",
        "amazon-cloudfront",
        "service:networking-content-delivery:amazon-cloudfront",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "aws_iam_role",
        "aws-identity-and-access-management",
        "service:security-identity-compliance:aws-identity-and-access-management",
        "security-identity-compliance",
        NodeKind::Service,
    ),
    (
        "aws_iam_policy",
        "aws-identity-and-access-management",
        "service:security-identity-compliance:aws-identity-and-access-management",
        "security-identity-compliance",
        NodeKind::Service,
    ),
    (
        "aws_apigatewayv2_api",
        "amazon-api-gateway",
        "service:networking-content-delivery:amazon-api-gateway",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "aws_elasticache_replication_group",
        "amazon-elasticache",
        "service:database:amazon-elasticache",
        "database",
        NodeKind::Database,
    ),
    (
        "aws_cloudwatch_log_group",
        "amazon-cloudwatch",
        "service:management-governance:amazon-cloudwatch",
        "management-governance",
        NodeKind::Service,
    ),
];

pub(crate) fn map_terraform_resource_type(tf_type: &str, body_hint: &str) -> Option<TfMapping> {
    match tf_type {
        "aws_vpc" => Some(TfMapping::Container(ContainerKind::Vpc)),
        "aws_subnet" => Some(TfMapping::Container(
            if body_hint.contains("map_public_ip_on_launch = true")
                || body_hint.to_ascii_lowercase().contains("public")
            {
                ContainerKind::PublicSubnet
            } else {
                ContainerKind::PrivateSubnet
            },
        )),
        "aws_security_group" => Some(TfMapping::Container(ContainerKind::SecurityGroup)),
        other => TF_NODE_MAPPINGS.iter().find(|(t, ..)| *t == other).map(
            |(_, slug, entry_id, category, kind)| TfMapping::Node {
                slug,
                entry_id,
                category,
                kind: kind.clone(),
            },
        ),
    }
}

pub(crate) fn sanitize_stable_id(prefix: &str, raw: &str) -> String {
    let mut out = String::from(prefix);
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    out
}

struct ParsedTfResource {
    addr: String,
    rtype: String,
    rname: String,
    attrs: BTreeMap<String, String>,
    body: String,
}

struct TfImportBuilder {
    containers: Vec<Container>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    unknown_resources: Vec<OpaqueIacResource>,
    warnings: Vec<IacWarning>,
    container_ids: BTreeSet<String>,
    redactor: Redactor,
}

impl TfImportBuilder {
    fn new(source_id: &str) -> Self {
        Self {
            containers: vec![build_root_cloud_container(
                "AWS Cloud (Terraform Import)",
                source_id,
            )],
            nodes: Vec::new(),
            edges: Vec::new(),
            unknown_resources: Vec::new(),
            warnings: Vec::new(),
            container_ids: BTreeSet::from(["aws_cloud".to_string()]),
            redactor: Redactor::new(),
        }
    }

    fn register_resource(&mut self, res: &ParsedTfResource, stable_id: String) {
        let metadata = build_tf_metadata(&res.addr, &res.rtype, &res.attrs, &self.redactor);
        match map_terraform_resource_type(&res.rtype, &res.body) {
            Some(TfMapping::Container(ckind)) => {
                self.container_ids.insert(stable_id.clone());
                self.containers.push(build_imported_container(
                    stable_id, ckind, &res.rname, &res.rtype, metadata, None,
                ));
            }
            Some(TfMapping::Node {
                slug,
                entry_id,
                category,
                kind,
            }) => {
                let spec = ImportedNodeSpec {
                    slug,
                    entry_id,
                    category,
                    kind,
                };
                self.nodes.push(build_imported_node(
                    stable_id, spec, &res.rname, &res.rtype, metadata, None,
                ));
            }
            None => {
                let (safe_summary, _) = self.redactor.redact_text(&res.body);
                self.unknown_resources.push(OpaqueIacResource {
                    address: res.addr.clone(),
                    resource_type: res.rtype.clone(),
                    raw_summary: safe_summary.chars().take(240).collect(),
                });
                self.warnings.push(IacWarning {
                    code: "IAC_UNKNOWN_RESOURCE".to_string(),
                    element_id: res.addr.clone(),
                    message: format!(
                        "Terraform resource type '{}' is preserved as opaque (not guessed)",
                        res.rtype
                    ),
                });
            }
        }
    }

    fn wire_references(
        &mut self,
        parsed_resources: &[ParsedTfResource],
        addr_to_id: &BTreeMap<String, String>,
    ) {
        let node_ids: BTreeSet<String> = self.nodes.iter().map(|n| n.id.clone()).collect();
        let mut edge_seen = BTreeSet::new();
        for res in parsed_resources {
            let Some(src_id) = addr_to_id.get(&res.addr).cloned() else {
                continue;
            };
            for (target_addr, target_id) in addr_to_id {
                if target_addr == &res.addr || !res.body.contains(target_addr.as_str()) {
                    continue;
                }
                if self.container_ids.contains(target_id) {
                    self.assign_default_parent(&src_id, target_id);
                } else if node_ids.contains(&src_id)
                    && node_ids.contains(target_id)
                    && edge_seen.insert((src_id.clone(), target_id.clone()))
                {
                    self.edges.push(Edge {
                        id: format!("e_{src_id}_{target_id}"),
                        from: src_id.clone(),
                        to: target_id.clone(),
                        label: None,
                        description: None,
                        direction: EdgeDirection::OneWay,
                        relation: Some(EdgeRelation::Traffic),
                        style: None,
                        iac_dependency: Some(true),
                        simulation_action: None,
                    });
                }
            }
        }
    }

    fn assign_default_parent(&mut self, src_id: &str, target_id: &str) {
        if let Some(c) = self.containers.iter_mut().find(|c| c.id == src_id) {
            if c.parent.as_deref() == Some("aws_cloud") {
                c.parent = Some(target_id.to_string());
            }
        }
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == src_id) {
            if n.parent.as_deref() == Some("aws_cloud") {
                n.parent = Some(target_id.to_string());
            }
        }
    }
}

/// Imports one or more Terraform `.tf` source files offline into a preview `ArchitectureDocument`.
pub fn import_terraform_hcl(source_id: &str, files: &BTreeMap<String, String>) -> IacImportPreview {
    let validation = validate_hcl_files(files);
    let (parsed_resources, addr_to_id) = collect_parsed_tf_resources(files);

    let mut builder = TfImportBuilder::new(source_id);
    for res in &parsed_resources {
        if let Some(stable_id) = addr_to_id.get(&res.addr).cloned() {
            builder.register_resource(res, stable_id);
        }
    }
    builder.wire_references(&parsed_resources, &addr_to_id);

    let mapped_count = builder.containers.len().saturating_sub(1) + builder.nodes.len();
    let doc = build_tf_document(
        source_id,
        builder.containers,
        builder.nodes,
        builder.edges,
        &builder.unknown_resources,
    );

    IacImportPreview {
        source_kind: "terraform_source".to_string(),
        source_id: source_id.to_string(),
        document: doc,
        mapped_count,
        unknown_resources: builder.unknown_resources,
        warnings: builder.warnings,
        validation: Some(validation),
        requires_approval: true,
    }
}

fn collect_parsed_tf_resources(
    files: &BTreeMap<String, String>,
) -> (Vec<ParsedTfResource>, BTreeMap<String, String>) {
    let mut addr_to_id = BTreeMap::new();
    let mut parsed_resources = Vec::new();
    for (fname, content) in files {
        let (blocks, _) = parse_hcl_blocks(fname, content);
        for b in blocks {
            if b.block_type != "resource" || b.labels.len() < 2 {
                continue;
            }
            let rtype = b.labels[0].clone();
            let rname = b.labels[1].clone();
            let addr = format!("{rtype}.{rname}");
            let stable_id = sanitize_stable_id("tf_", &addr);
            addr_to_id.insert(addr.clone(), stable_id);
            parsed_resources.push(ParsedTfResource {
                addr,
                rtype,
                rname,
                attrs: b.attributes,
                body: b.raw_body,
            });
        }
    }
    (parsed_resources, addr_to_id)
}

fn build_tf_metadata(
    addr: &str,
    rtype: &str,
    attrs: &BTreeMap<String, String>,
    redactor: &Redactor,
) -> BTreeMap<String, Value> {
    let mut metadata = BTreeMap::new();
    metadata.insert("terraform_address".to_string(), json!(addr));
    metadata.insert("terraform_type".to_string(), json!(rtype));
    for (k, v) in attrs {
        let (safe_v, _) = redactor.redact_text(v);
        if k == "storage_encrypted" || k == "multi_az" || k == "publicly_accessible" {
            metadata.insert(k.clone(), json!(safe_v.trim_matches('"') == "true"));
        } else if k == "backup_retention_period" {
            if let Ok(n) = safe_v.trim_matches('"').parse::<u64>() {
                metadata.insert(k.clone(), json!(n));
            }
        } else if k == "cidr_blocks" || k == "ingress_cidr" {
            metadata.insert("ingress_cidr".to_string(), json!(safe_v));
        } else {
            metadata.insert(k.clone(), json!(safe_v.trim_matches('"')));
        }
    }
    metadata
}

fn build_tf_document(
    source_id: &str,
    containers: Vec<Container>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    unknown_resources: &[OpaqueIacResource],
) -> ArchitectureDocument {
    let mut extensions: BTreeMap<String, Value> = BTreeMap::new();
    if !unknown_resources.is_empty() {
        extensions.insert(
            "opaque_iac_resources".to_string(),
            serde_json::to_value(unknown_resources).unwrap_or_else(|_| json!([])),
        );
    }

    ArchitectureDocument {
        schema_version: 1,
        spec_revision: "1.2".to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: sanitize_stable_id("tf_import_", source_id),
            title: format!("Terraform Import — {source_id}"),
            description: Some("Read-only offline Terraform HCL import preview".to_string()),
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: vec!["terraform".to_string(), "import".to_string()],
        },
        profiles: DocumentProfiles::default(),
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Imported Terraform".to_string(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology {
                containers,
                nodes,
                edges,
                annotations: Vec::new(),
            },
            layout_overrides: LayoutOverrides::default(),
            projections: PageProjections::default(),
        }],
        extensions,
    }
}
