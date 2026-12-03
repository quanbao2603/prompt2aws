//! Pure offline Terraform HCL source importer (`ECA-4`, §6 C1).
//!
//! Parses Terraform `.tf` files into a canonical preview `ArchitectureDocument` with stable
//! Terraform-address identities (`tf:<type>.<name>`), catalog mapping across all 17 core AWS
//! resource types, and opaque preservation (`IAC_UNKNOWN_RESOURCE`) for unrecognized types.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, CatalogEntryKind, CatalogRef, Container,
    ContainerIacSlot, ContainerKind, DocumentMeta, Edge, EdgeDirection, EdgeRelation,
    FlowDirection, Node, NodeIacSlot, NodeKind, Topology,
};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::projection::PageProjections;
use p2a_security::Redactor;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::hcl_validate::{parse_hcl_blocks, validate_hcl_files, HclValidationReport};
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

pub(crate) fn map_terraform_resource_type(tf_type: &str, body_hint: &str) -> Option<TfMapping> {
    match tf_type {
        "aws_vpc" => Some(TfMapping::Container(ContainerKind::Vpc)),
        "aws_subnet" => {
            if body_hint.contains("map_public_ip_on_launch = true")
                || body_hint.to_ascii_lowercase().contains("public")
            {
                Some(TfMapping::Container(ContainerKind::PublicSubnet))
            } else {
                Some(TfMapping::Container(ContainerKind::PrivateSubnet))
            }
        }
        "aws_security_group" => Some(TfMapping::Container(ContainerKind::SecurityGroup)),
        "aws_instance" => Some(TfMapping::Node {
            slug: "amazon-ec2",
            entry_id: "service:compute:amazon-ec2",
            category: "compute",
            kind: NodeKind::Service,
        }),
        "aws_lb" | "aws_alb" => Some(TfMapping::Node {
            slug: "elastic-load-balancing",
            entry_id: "service:networking-content-delivery:elastic-load-balancing",
            category: "networking-content-delivery",
            kind: NodeKind::Service,
        }),
        "aws_lb_target_group" => Some(TfMapping::Node {
            slug: "elastic-load-balancing",
            entry_id: "service:networking-content-delivery:elastic-load-balancing",
            category: "networking-content-delivery",
            kind: NodeKind::Resource,
        }),
        "aws_db_instance" => Some(TfMapping::Node {
            slug: "amazon-rds",
            entry_id: "service:database:amazon-rds",
            category: "database",
            kind: NodeKind::Database,
        }),
        "aws_dynamodb_table" => Some(TfMapping::Node {
            slug: "amazon-dynamodb",
            entry_id: "service:database:amazon-dynamodb",
            category: "database",
            kind: NodeKind::Database,
        }),
        "aws_s3_bucket" => Some(TfMapping::Node {
            slug: "amazon-simple-storage-service",
            entry_id: "service:storage:amazon-simple-storage-service",
            category: "storage",
            kind: NodeKind::Service,
        }),
        "aws_lambda_function" => Some(TfMapping::Node {
            slug: "aws-lambda",
            entry_id: "service:compute:aws-lambda",
            category: "compute",
            kind: NodeKind::Service,
        }),
        "aws_ecs_cluster" | "aws_ecs_service" => Some(TfMapping::Node {
            slug: "amazon-elastic-container-service",
            entry_id: "service:containers:amazon-elastic-container-service",
            category: "containers",
            kind: NodeKind::Service,
        }),
        "aws_sqs_queue" => Some(TfMapping::Node {
            slug: "amazon-simple-queue-service",
            entry_id: "service:app-integration:amazon-simple-queue-service",
            category: "app-integration",
            kind: NodeKind::Queue,
        }),
        "aws_sns_topic" => Some(TfMapping::Node {
            slug: "amazon-simple-notification-service",
            entry_id: "service:app-integration:amazon-simple-notification-service",
            category: "app-integration",
            kind: NodeKind::Queue,
        }),
        "aws_cloudfront_distribution" => Some(TfMapping::Node {
            slug: "amazon-cloudfront",
            entry_id: "service:networking-content-delivery:amazon-cloudfront",
            category: "networking-content-delivery",
            kind: NodeKind::Service,
        }),
        "aws_iam_role" | "aws_iam_policy" => Some(TfMapping::Node {
            slug: "aws-identity-and-access-management",
            entry_id: "service:security-identity-compliance:aws-identity-and-access-management",
            category: "security-identity-compliance",
            kind: NodeKind::Service,
        }),
        "aws_apigatewayv2_api" => Some(TfMapping::Node {
            slug: "amazon-api-gateway",
            entry_id: "service:networking-content-delivery:amazon-api-gateway",
            category: "networking-content-delivery",
            kind: NodeKind::Service,
        }),
        "aws_elasticache_replication_group" => Some(TfMapping::Node {
            slug: "amazon-elasticache",
            entry_id: "service:database:amazon-elasticache",
            category: "database",
            kind: NodeKind::Database,
        }),
        "aws_cloudwatch_log_group" => Some(TfMapping::Node {
            slug: "amazon-cloudwatch",
            entry_id: "service:management-governance:amazon-cloudwatch",
            category: "management-governance",
            kind: NodeKind::Service,
        }),
        _ => None,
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

/// Imports one or more Terraform `.tf` source files offline into a preview `ArchitectureDocument`.
pub fn import_terraform_hcl(source_id: &str, files: &BTreeMap<String, String>) -> IacImportPreview {
    let validation = validate_hcl_files(files);
    let redactor = Redactor::new();

    let mut containers = vec![Container {
        id: "aws_cloud".to_string(),
        kind: ContainerKind::AwsCloud,
        label: "AWS Cloud (Terraform Import)".to_string(),
        subtitle: Some(source_id.to_string()),
        parent: None,
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    }];
    let mut nodes: Vec<Node> = Vec::new();
    let mut edges: Vec<Edge> = Vec::new();
    let mut unknown_resources: Vec<OpaqueIacResource> = Vec::new();
    let mut warnings: Vec<IacWarning> = Vec::new();

    struct ParsedTfResource {
        addr: String,
        rtype: String,
        rname: String,
        attrs: BTreeMap<String, String>,
        body: String,
    }

    // Map Terraform address (`aws_vpc.main`) -> canonical element ID (`tf_aws_vpc_main`)
    let mut addr_to_id: BTreeMap<String, String> = BTreeMap::new();
    let mut container_ids: BTreeSet<String> = BTreeSet::from(["aws_cloud".to_string()]);
    let mut parsed_resources: Vec<ParsedTfResource> = Vec::new();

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

    // First pass: create containers and nodes
    for ParsedTfResource {
        addr,
        rtype,
        rname,
        attrs,
        body,
    } in &parsed_resources
    {
        let Some(stable_id) = addr_to_id.get(addr).cloned() else {
            continue;
        };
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

        match map_terraform_resource_type(rtype, body) {
            Some(TfMapping::Container(ckind)) => {
                container_ids.insert(stable_id.clone());
                containers.push(Container {
                    id: stable_id,
                    kind: ckind,
                    label: rname.clone(),
                    subtitle: Some(rtype.clone()),
                    parent: Some("aws_cloud".to_string()),
                    icon_ref: None,
                    border_style: None,
                    metadata,
                    iac: Some(ContainerIacSlot {
                        resource_type: Some(rtype.clone()),
                        resource_name: Some(rname.clone()),
                        custom_args: BTreeMap::new(),
                    }),
                    aws_ref: None,
                });
            }
            Some(TfMapping::Node {
                slug,
                entry_id,
                category,
                kind,
            }) => {
                nodes.push(Node {
                    id: stable_id,
                    kind,
                    label: rname.clone(),
                    subtitle: Some(rtype.clone()),
                    parent: Some("aws_cloud".to_string()),
                    catalog_ref: Some(CatalogRef {
                        catalog_id: "aws-icons".to_string(),
                        entry_id: entry_id.to_string(),
                        kind: CatalogEntryKind::Service,
                        category: Some(category.to_string()),
                        slug: slug.to_string(),
                        asset: None,
                        service_entry_id: None,
                        aliases: Vec::new(),
                        catalog_content_hash: None,
                    }),
                    icon_ref: None,
                    metadata,
                    iac: Some(NodeIacSlot {
                        resource_type: Some(rtype.clone()),
                        resource_name: Some(rname.clone()),
                        custom_args: BTreeMap::new(),
                    }),
                    pricing: None,
                    simulation: None,
                    aws_ref: None,
                    custom_data: BTreeMap::new(),
                });
            }
            None => {
                let (safe_summary, _) = redactor.redact_text(body);
                unknown_resources.push(OpaqueIacResource {
                    address: addr.clone(),
                    resource_type: rtype.clone(),
                    raw_summary: safe_summary.chars().take(240).collect(),
                });
                warnings.push(IacWarning {
                    code: "IAC_UNKNOWN_RESOURCE".to_string(),
                    element_id: addr.clone(),
                    message: format!(
                        "Terraform resource type '{rtype}' is preserved as opaque (not guessed)"
                    ),
                });
            }
        }
    }

    // Second pass: resolve parent container bindings (`vpc_id`, `subnet_id`) & cross-resource edges
    let node_ids: BTreeSet<String> = nodes.iter().map(|n| n.id.clone()).collect();
    let mut edge_seen = BTreeSet::new();
    for ParsedTfResource { addr, body, .. } in &parsed_resources {
        let Some(src_id) = addr_to_id.get(addr).cloned() else {
            continue;
        };
        for (target_addr, target_id) in &addr_to_id {
            if target_addr == addr || !body.contains(target_addr.as_str()) {
                continue;
            }
            if container_ids.contains(target_id) {
                if let Some(c) = containers.iter_mut().find(|c| c.id == src_id) {
                    if c.parent.as_deref() == Some("aws_cloud") {
                        c.parent = Some(target_id.clone());
                    }
                }
                if let Some(n) = nodes.iter_mut().find(|n| n.id == src_id) {
                    if n.parent.as_deref() == Some("aws_cloud") {
                        n.parent = Some(target_id.clone());
                    }
                }
            } else if node_ids.contains(&src_id) && node_ids.contains(target_id) {
                let key = (src_id.clone(), target_id.clone());
                if edge_seen.insert(key) {
                    edges.push(Edge {
                        id: format!("e_{}_{}", src_id, target_id),
                        from: src_id.clone(),
                        to: target_id.clone(),
                        label: None,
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

    let mapped_count = (containers.len().saturating_sub(1)) + nodes.len();
    let mut extensions: BTreeMap<String, Value> = BTreeMap::new();
    if !unknown_resources.is_empty() {
        extensions.insert(
            "opaque_iac_resources".to_string(),
            serde_json::to_value(&unknown_resources).unwrap_or_else(|_| json!([])),
        );
    }

    let doc = ArchitectureDocument {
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
    };

    IacImportPreview {
        source_kind: "terraform_source".to_string(),
        source_id: source_id.to_string(),
        document: doc,
        mapped_count,
        unknown_resources,
        warnings,
        validation: Some(validation),
        requires_approval: true,
    }
}
