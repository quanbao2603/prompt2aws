//! Pure offline CloudFormation & synthesized AWS CDK template importer (`ECA-4`, §6 C3).
//!
//! Preserves Logical ID, Resource Type, `DependsOn`, nested stack boundaries, Parameter refs,
//! and unresolved intrinsic functions (`Ref`, `Fn::GetAtt`, `Fn::Sub`, etc.) as opaque metadata.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, Container, ContainerKind, DocumentMeta, Edge,
    EdgeDirection, EdgeRelation, FlowDirection, Node, NodeKind, Topology,
};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::projection::PageProjections;
use p2a_security_core::Redactor;
use serde_json::{json, Map, Value};

use crate::hcl_validate::MAX_HCL_BYTES;
use crate::mapping::{
    build_imported_container, build_imported_node, build_root_cloud_container, ImportedNodeSpec,
};
use crate::tf_import::{sanitize_stable_id, IacImportPreview, OpaqueIacResource};
use crate::{IacError, IacWarning};

pub const MAX_CFN_RESOURCES: usize = 500;

enum CfnMapping {
    Container(ContainerKind),
    Node {
        slug: &'static str,
        entry_id: &'static str,
        category: &'static str,
        kind: NodeKind,
    },
}

const CFN_NODE_MAPPINGS: &[(&str, &str, &str, &str, NodeKind)] = &[
    (
        "AWS::EC2::Instance",
        "amazon-ec2",
        "service:compute:amazon-ec2",
        "compute",
        NodeKind::Service,
    ),
    (
        "AWS::ElasticLoadBalancingV2::LoadBalancer",
        "elastic-load-balancing",
        "service:networking-content-delivery:elastic-load-balancing",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "AWS::RDS::DBInstance",
        "amazon-rds",
        "service:database:amazon-rds",
        "database",
        NodeKind::Database,
    ),
    (
        "AWS::RDS::DBCluster",
        "amazon-rds",
        "service:database:amazon-rds",
        "database",
        NodeKind::Database,
    ),
    (
        "AWS::DynamoDB::Table",
        "amazon-dynamodb",
        "service:database:amazon-dynamodb",
        "database",
        NodeKind::Database,
    ),
    (
        "AWS::S3::Bucket",
        "amazon-simple-storage-service",
        "service:storage:amazon-simple-storage-service",
        "storage",
        NodeKind::Service,
    ),
    (
        "AWS::Lambda::Function",
        "aws-lambda",
        "service:compute:aws-lambda",
        "compute",
        NodeKind::Service,
    ),
    (
        "AWS::ECS::Cluster",
        "amazon-elastic-container-service",
        "service:containers:amazon-elastic-container-service",
        "containers",
        NodeKind::Service,
    ),
    (
        "AWS::ECS::Service",
        "amazon-elastic-container-service",
        "service:containers:amazon-elastic-container-service",
        "containers",
        NodeKind::Service,
    ),
    (
        "AWS::SQS::Queue",
        "amazon-simple-queue-service",
        "service:app-integration:amazon-simple-queue-service",
        "app-integration",
        NodeKind::Queue,
    ),
    (
        "AWS::SNS::Topic",
        "amazon-simple-notification-service",
        "service:app-integration:amazon-simple-notification-service",
        "app-integration",
        NodeKind::Queue,
    ),
    (
        "AWS::CloudFront::Distribution",
        "amazon-cloudfront",
        "service:networking-content-delivery:amazon-cloudfront",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "AWS::ApiGatewayV2::Api",
        "amazon-api-gateway",
        "service:networking-content-delivery:amazon-api-gateway",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "AWS::ApiGateway::RestApi",
        "amazon-api-gateway",
        "service:networking-content-delivery:amazon-api-gateway",
        "networking-content-delivery",
        NodeKind::Service,
    ),
    (
        "AWS::IAM::Role",
        "aws-identity-and-access-management",
        "service:security-identity-compliance:aws-identity-and-access-management",
        "security-identity-compliance",
        NodeKind::Service,
    ),
    (
        "AWS::IAM::Policy",
        "aws-identity-and-access-management",
        "service:security-identity-compliance:aws-identity-and-access-management",
        "security-identity-compliance",
        NodeKind::Service,
    ),
    (
        "AWS::Logs::LogGroup",
        "amazon-cloudwatch",
        "service:management-governance:amazon-cloudwatch",
        "management-governance",
        NodeKind::Service,
    ),
];

fn map_cfn_type(cfn_type: &str, props: &Value) -> Option<CfnMapping> {
    match cfn_type {
        "AWS::EC2::VPC" => Some(CfnMapping::Container(ContainerKind::Vpc)),
        "AWS::EC2::Subnet" => Some(CfnMapping::Container(
            if props.get("MapPublicIpOnLaunch").and_then(Value::as_bool) == Some(true) {
                ContainerKind::PublicSubnet
            } else {
                ContainerKind::PrivateSubnet
            },
        )),
        "AWS::EC2::SecurityGroup" => Some(CfnMapping::Container(ContainerKind::SecurityGroup)),
        "AWS::CloudFormation::Stack" => Some(CfnMapping::Container(ContainerKind::ComponentGroup)),
        other => CFN_NODE_MAPPINGS.iter().find(|(t, ..)| *t == other).map(
            |(_, slug, entry_id, category, kind)| CfnMapping::Node {
                slug,
                entry_id,
                category,
                kind: kind.clone(),
            },
        ),
    }
}

fn collect_intrinsics(val: &Value, out: &mut Vec<Value>, depth: usize) {
    if depth > 16 || out.len() >= 32 {
        return;
    }
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                if k == "Ref" || k.starts_with("Fn::") {
                    out.push(json!({ k: v }));
                } else {
                    collect_intrinsics(v, out, depth + 1);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_intrinsics(item, out, depth + 1);
            }
        }
        _ => {}
    }
}

struct CfnImportBuilder {
    containers: Vec<Container>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    unknown_resources: Vec<OpaqueIacResource>,
    warnings: Vec<IacWarning>,
    container_ids: BTreeSet<String>,
    redactor: Redactor,
}

impl CfnImportBuilder {
    fn new(source_id: &str, is_cdk: bool) -> Self {
        let label = if is_cdk {
            "AWS Cloud (CDK Synthesized)"
        } else {
            "AWS Cloud (CloudFormation)"
        };
        Self {
            containers: vec![build_root_cloud_container(label, source_id)],
            nodes: Vec::new(),
            edges: Vec::new(),
            unknown_resources: Vec::new(),
            warnings: Vec::new(),
            container_ids: BTreeSet::from(["aws_cloud".to_string()]),
            redactor: Redactor::new(),
        }
    }

    fn register_resource(&mut self, logical_id: &str, stable_id: String, entry: &Value) {
        let rtype = entry
            .get("Type")
            .and_then(Value::as_str)
            .unwrap_or("Unknown");
        if rtype == "AWS::CDK::Metadata" {
            return;
        }
        let props = entry.get("Properties").cloned().unwrap_or(Value::Null);
        let metadata = build_cfn_metadata(logical_id, rtype, entry, &props);

        match map_cfn_type(rtype, &props) {
            Some(CfnMapping::Container(ckind)) => {
                self.container_ids.insert(stable_id.clone());
                self.containers.push(build_imported_container(
                    stable_id, ckind, logical_id, rtype, metadata, None,
                ));
            }
            Some(CfnMapping::Node {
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
                    stable_id, spec, logical_id, rtype, metadata, None,
                ));
            }
            None => {
                let (safe_raw, _) = self.redactor.redact_text(&entry.to_string());
                self.unknown_resources.push(OpaqueIacResource {
                    address: logical_id.to_string(),
                    resource_type: rtype.to_string(),
                    raw_summary: safe_raw.chars().take(240).collect(),
                });
                self.warnings.push(IacWarning {
                    code: "IAC_UNKNOWN_RESOURCE".to_string(),
                    element_id: logical_id.to_string(),
                    message: format!("CloudFormation resource type '{rtype}' preserved as opaque"),
                });
            }
        }
    }

    fn wire_relationships(
        &mut self,
        resources_map: &Map<String, Value>,
        logical_to_id: &BTreeMap<String, String>,
    ) {
        let node_ids: BTreeSet<String> = self.nodes.iter().map(|n| n.id.clone()).collect();
        for (logical_id, entry) in resources_map {
            let Some(src_id) = logical_to_id.get(logical_id) else {
                continue;
            };
            for dep in extract_depends_on(entry) {
                if let Some(dst_id) = logical_to_id.get(&dep) {
                    if node_ids.contains(src_id) && node_ids.contains(dst_id) && src_id != dst_id {
                        self.edges.push(Edge {
                            id: format!("e_{src_id}_{dst_id}"),
                            from: src_id.clone(),
                            to: dst_id.clone(),
                            label: Some("DependsOn".to_string()),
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
            self.wire_container_parent(src_id, entry, logical_to_id);
        }
    }

    fn wire_container_parent(
        &mut self,
        src_id: &str,
        entry: &Value,
        logical_to_id: &BTreeMap<String, String>,
    ) {
        let Some(props) = entry.get("Properties").and_then(Value::as_object) else {
            return;
        };
        for ref_key in ["SubnetId", "VpcId"] {
            let Some(target_logical) = props
                .get(ref_key)
                .and_then(|v| v.get("Ref"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if let Some(target_id) = logical_to_id.get(target_logical) {
                if self.container_ids.contains(target_id) {
                    if let Some(c) = self.containers.iter_mut().find(|c| c.id == src_id) {
                        c.parent = Some(target_id.clone());
                    }
                    if let Some(n) = self.nodes.iter_mut().find(|n| n.id == src_id) {
                        n.parent = Some(target_id.clone());
                    }
                }
            }
        }
    }
}

/// Imports a CloudFormation or synthesized AWS CDK template (YAML or JSON) offline.
pub fn import_cloudformation_template(
    source_id: &str,
    template_text: &str,
) -> Result<IacImportPreview, IacError> {
    let root = parse_cfn_root(template_text)?;
    let resources_map = root
        .get("Resources")
        .and_then(Value::as_object)
        .ok_or_else(|| IacError::InvalidInput {
            reason: "CloudFormation template missing top-level 'Resources' map".to_string(),
        })?;
    if resources_map.len() > MAX_CFN_RESOURCES {
        return Err(IacError::LimitExceeded {
            limit: "cfn_resources",
            actual: resources_map.len(),
            max: MAX_CFN_RESOURCES,
        });
    }

    let is_cdk = template_text.contains("aws:cdk:path") || template_text.contains("CDKMetadata");
    let logical_to_id: BTreeMap<String, String> = resources_map
        .keys()
        .map(|k| (k.clone(), sanitize_stable_id("cfn_", k)))
        .collect();

    let mut builder = CfnImportBuilder::new(source_id, is_cdk);
    for (logical_id, entry) in resources_map {
        let stable_id = logical_to_id
            .get(logical_id)
            .cloned()
            .unwrap_or_else(|| sanitize_stable_id("cfn_", logical_id));
        builder.register_resource(logical_id, stable_id, entry);
    }
    builder.wire_relationships(resources_map, &logical_to_id);

    let mapped_count = builder.containers.len().saturating_sub(1) + builder.nodes.len();
    let doc = build_cfn_document(
        source_id,
        is_cdk,
        builder.containers,
        builder.nodes,
        builder.edges,
    );

    Ok(IacImportPreview {
        source_kind: if is_cdk {
            "cdk_cloudformation".to_string()
        } else {
            "cloudformation_template".to_string()
        },
        source_id: source_id.to_string(),
        document: doc,
        mapped_count,
        unknown_resources: builder.unknown_resources,
        warnings: builder.warnings,
        validation: None,
        requires_approval: true,
    })
}

fn parse_cfn_root(template_text: &str) -> Result<Value, IacError> {
    if template_text.len() > MAX_HCL_BYTES {
        return Err(IacError::LimitExceeded {
            limit: "cfn_template_bytes",
            actual: template_text.len(),
            max: MAX_HCL_BYTES,
        });
    }
    serde_json::from_str(template_text)
        .or_else(|_| serde_yaml_ng::from_str(template_text))
        .map_err(|e| IacError::ParseError {
            format: "CloudFormation YAML/JSON",
            reason: e.to_string(),
        })
}

fn build_cfn_metadata(
    logical_id: &str,
    rtype: &str,
    entry: &Value,
    props: &Value,
) -> BTreeMap<String, Value> {
    let mut metadata = BTreeMap::new();
    metadata.insert("cfn_logical_id".to_string(), json!(logical_id));
    metadata.insert("cfn_resource_type".to_string(), json!(rtype));
    if let Some(cdk_path) = entry
        .get("Metadata")
        .and_then(|m| m.get("aws:cdk:path"))
        .and_then(Value::as_str)
    {
        metadata.insert("cdk_construct_path".to_string(), json!(cdk_path));
    }

    let mut intrinsics = Vec::new();
    collect_intrinsics(props, &mut intrinsics, 0);
    if !intrinsics.is_empty() {
        metadata.insert("opaque_intrinsics".to_string(), json!(intrinsics));
    }
    if let Some(enc) = props.get("StorageEncrypted").and_then(Value::as_bool) {
        metadata.insert("storage_encrypted".to_string(), json!(enc));
    }
    if let Some(maz) = props.get("MultiAZ").and_then(Value::as_bool) {
        metadata.insert("multi_az".to_string(), json!(maz));
    }
    if let Some(pub_db) = props.get("PubliclyAccessible").and_then(Value::as_bool) {
        metadata.insert("publicly_accessible".to_string(), json!(pub_db));
    }
    if let Some(pab) = props.get("PublicAccessBlockConfiguration") {
        let blocked = pab.get("BlockPublicAcls").and_then(Value::as_bool) == Some(true)
            && pab.get("BlockPublicPolicy").and_then(Value::as_bool) == Some(true);
        metadata.insert("public_access_block".to_string(), json!(blocked));
    }
    metadata
}

fn extract_depends_on(entry: &Value) -> Vec<String> {
    let mut deps = Vec::new();
    if let Some(d) = entry.get("DependsOn") {
        if let Some(s) = d.as_str() {
            deps.push(s.to_string());
        } else if let Some(arr) = d.as_array() {
            for item in arr {
                if let Some(s) = item.as_str() {
                    deps.push(s.to_string());
                }
            }
        }
    }
    deps
}

fn build_cfn_document(
    source_id: &str,
    is_cdk: bool,
    containers: Vec<Container>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: 1,
        spec_revision: "1.2".to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: sanitize_stable_id("cfn_import_", source_id),
            title: format!(
                "{} Import — {source_id}",
                if is_cdk { "AWS CDK" } else { "CloudFormation" }
            ),
            description: Some(
                "Read-only offline CloudFormation/CDK template import preview".to_string(),
            ),
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: vec![
                if is_cdk { "cdk" } else { "cloudformation" }.to_string(),
                "import".to_string(),
            ],
        },
        profiles: DocumentProfiles::default(),
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Imported Stack".to_string(),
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
        extensions: BTreeMap::new(),
    }
}
