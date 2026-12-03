//! Pure offline CloudFormation & synthesized AWS CDK template importer (`ECA-4`, §6 C3).
//!
//! Preserves Logical ID, Resource Type, `DependsOn`, nested stack boundaries, Parameter refs,
//! and unresolved intrinsic functions (`Ref`, `Fn::GetAtt`, `Fn::Sub`, etc.) as opaque metadata.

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
use serde_json::{json, Value};

use crate::hcl_validate::MAX_HCL_BYTES;
use crate::tf_import::{sanitize_stable_id, IacImportPreview, OpaqueIacResource};
use crate::IacWarning;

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

fn map_cfn_type(cfn_type: &str, props: &Value) -> Option<CfnMapping> {
    match cfn_type {
        "AWS::EC2::VPC" => Some(CfnMapping::Container(ContainerKind::Vpc)),
        "AWS::EC2::Subnet" => {
            if props.get("MapPublicIpOnLaunch").and_then(Value::as_bool) == Some(true) {
                Some(CfnMapping::Container(ContainerKind::PublicSubnet))
            } else {
                Some(CfnMapping::Container(ContainerKind::PrivateSubnet))
            }
        }
        "AWS::EC2::SecurityGroup" => Some(CfnMapping::Container(ContainerKind::SecurityGroup)),
        "AWS::CloudFormation::Stack" => Some(CfnMapping::Container(ContainerKind::ComponentGroup)),
        "AWS::EC2::Instance" => Some(CfnMapping::Node {
            slug: "amazon-ec2",
            entry_id: "service:compute:amazon-ec2",
            category: "compute",
            kind: NodeKind::Service,
        }),
        "AWS::ElasticLoadBalancingV2::LoadBalancer" => Some(CfnMapping::Node {
            slug: "elastic-load-balancing",
            entry_id: "service:networking-content-delivery:elastic-load-balancing",
            category: "networking-content-delivery",
            kind: NodeKind::Service,
        }),
        "AWS::RDS::DBInstance" | "AWS::RDS::DBCluster" => Some(CfnMapping::Node {
            slug: "amazon-rds",
            entry_id: "service:database:amazon-rds",
            category: "database",
            kind: NodeKind::Database,
        }),
        "AWS::DynamoDB::Table" => Some(CfnMapping::Node {
            slug: "amazon-dynamodb",
            entry_id: "service:database:amazon-dynamodb",
            category: "database",
            kind: NodeKind::Database,
        }),
        "AWS::S3::Bucket" => Some(CfnMapping::Node {
            slug: "amazon-simple-storage-service",
            entry_id: "service:storage:amazon-simple-storage-service",
            category: "storage",
            kind: NodeKind::Service,
        }),
        "AWS::Lambda::Function" => Some(CfnMapping::Node {
            slug: "aws-lambda",
            entry_id: "service:compute:aws-lambda",
            category: "compute",
            kind: NodeKind::Service,
        }),
        "AWS::ECS::Cluster" | "AWS::ECS::Service" => Some(CfnMapping::Node {
            slug: "amazon-elastic-container-service",
            entry_id: "service:containers:amazon-elastic-container-service",
            category: "containers",
            kind: NodeKind::Service,
        }),
        "AWS::SQS::Queue" => Some(CfnMapping::Node {
            slug: "amazon-simple-queue-service",
            entry_id: "service:app-integration:amazon-simple-queue-service",
            category: "app-integration",
            kind: NodeKind::Queue,
        }),
        "AWS::SNS::Topic" => Some(CfnMapping::Node {
            slug: "amazon-simple-notification-service",
            entry_id: "service:app-integration:amazon-simple-notification-service",
            category: "app-integration",
            kind: NodeKind::Queue,
        }),
        "AWS::CloudFront::Distribution" => Some(CfnMapping::Node {
            slug: "amazon-cloudfront",
            entry_id: "service:networking-content-delivery:amazon-cloudfront",
            category: "networking-content-delivery",
            kind: NodeKind::Service,
        }),
        "AWS::ApiGatewayV2::Api" | "AWS::ApiGateway::RestApi" => Some(CfnMapping::Node {
            slug: "amazon-api-gateway",
            entry_id: "service:networking-content-delivery:amazon-api-gateway",
            category: "networking-content-delivery",
            kind: NodeKind::Service,
        }),
        "AWS::IAM::Role" | "AWS::IAM::Policy" => Some(CfnMapping::Node {
            slug: "aws-identity-and-access-management",
            entry_id: "service:security-identity-compliance:aws-identity-and-access-management",
            category: "security-identity-compliance",
            kind: NodeKind::Service,
        }),
        "AWS::Logs::LogGroup" => Some(CfnMapping::Node {
            slug: "amazon-cloudwatch",
            entry_id: "service:management-governance:amazon-cloudwatch",
            category: "management-governance",
            kind: NodeKind::Service,
        }),
        _ => None,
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

/// Imports a CloudFormation or synthesized AWS CDK template (YAML or JSON) offline.
pub fn import_cloudformation_template(
    source_id: &str,
    template_text: &str,
) -> Result<IacImportPreview, String> {
    if template_text.len() > MAX_HCL_BYTES {
        return Err(format!(
            "CloudFormation template exceeds max budget ({} > {MAX_HCL_BYTES} bytes)",
            template_text.len()
        ));
    }

    let root: Value = serde_json::from_str(template_text)
        .or_else(|_| serde_yaml_ng::from_str(template_text))
        .map_err(|e| format!("failed parsing CloudFormation YAML/JSON: {e}"))?;

    let resources_map = root
        .get("Resources")
        .and_then(Value::as_object)
        .ok_or_else(|| "CloudFormation template missing top-level 'Resources' map".to_string())?;
    if resources_map.len() > MAX_CFN_RESOURCES {
        return Err(format!(
            "CloudFormation resource count ({}) exceeds max budget ({MAX_CFN_RESOURCES})",
            resources_map.len()
        ));
    }

    let is_cdk = template_text.contains("aws:cdk:path") || template_text.contains("CDKMetadata");
    let redactor = Redactor::new();

    let mut containers = vec![Container {
        id: "aws_cloud".to_string(),
        kind: ContainerKind::AwsCloud,
        label: if is_cdk {
            "AWS Cloud (CDK Synthesized)".to_string()
        } else {
            "AWS Cloud (CloudFormation)".to_string()
        },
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

    let mut logical_to_id: BTreeMap<String, String> = BTreeMap::new();
    for logical_id in resources_map.keys() {
        logical_to_id.insert(logical_id.clone(), sanitize_stable_id("cfn_", logical_id));
    }

    let mut container_ids = BTreeSet::from(["aws_cloud".to_string()]);
    for (logical_id, entry) in resources_map {
        let rtype = entry
            .get("Type")
            .and_then(Value::as_str)
            .unwrap_or("Unknown");
        if rtype == "AWS::CDK::Metadata" {
            continue;
        }
        let props = entry.get("Properties").cloned().unwrap_or(Value::Null);
        let stable_id = logical_to_id
            .get(logical_id)
            .cloned()
            .unwrap_or_else(|| sanitize_stable_id("cfn_", logical_id));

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
        collect_intrinsics(&props, &mut intrinsics, 0);
        if !intrinsics.is_empty() {
            metadata.insert("opaque_intrinsics".to_string(), json!(intrinsics));
        }

        // Preserve key security/reliability metadata for Well-Architected evaluation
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

        match map_cfn_type(rtype, &props) {
            Some(CfnMapping::Container(ckind)) => {
                container_ids.insert(stable_id.clone());
                containers.push(Container {
                    id: stable_id,
                    kind: ckind,
                    label: logical_id.clone(),
                    subtitle: Some(rtype.to_string()),
                    parent: Some("aws_cloud".to_string()),
                    icon_ref: None,
                    border_style: None,
                    metadata,
                    iac: Some(ContainerIacSlot {
                        resource_type: Some(rtype.to_string()),
                        resource_name: Some(logical_id.clone()),
                        custom_args: BTreeMap::new(),
                    }),
                    aws_ref: None,
                });
            }
            Some(CfnMapping::Node {
                slug,
                entry_id,
                category,
                kind,
            }) => {
                nodes.push(Node {
                    id: stable_id,
                    kind,
                    label: logical_id.clone(),
                    subtitle: Some(rtype.to_string()),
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
                        resource_type: Some(rtype.to_string()),
                        resource_name: Some(logical_id.clone()),
                        custom_args: BTreeMap::new(),
                    }),
                    pricing: None,
                    simulation: None,
                    aws_ref: None,
                    custom_data: BTreeMap::new(),
                });
            }
            None => {
                let (safe_raw, _) = redactor.redact_text(&entry.to_string());
                unknown_resources.push(OpaqueIacResource {
                    address: logical_id.clone(),
                    resource_type: rtype.to_string(),
                    raw_summary: safe_raw.chars().take(240).collect(),
                });
                warnings.push(IacWarning {
                    code: "IAC_UNKNOWN_RESOURCE".to_string(),
                    element_id: logical_id.clone(),
                    message: format!("CloudFormation resource type '{rtype}' preserved as opaque"),
                });
            }
        }
    }

    // Wire DependsOn edges and VPC/Subnet parent references
    let node_ids: BTreeSet<String> = nodes.iter().map(|n| n.id.clone()).collect();
    for (logical_id, entry) in resources_map {
        let Some(src_id) = logical_to_id.get(logical_id) else {
            continue;
        };
        // DependsOn can be string or array of strings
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
        for dep in deps {
            if let Some(dst_id) = logical_to_id.get(&dep) {
                if node_ids.contains(src_id) && node_ids.contains(dst_id) && src_id != dst_id {
                    edges.push(Edge {
                        id: format!("e_{src_id}_{dst_id}"),
                        from: src_id.clone(),
                        to: dst_id.clone(),
                        label: Some("DependsOn".to_string()),
                        direction: EdgeDirection::OneWay,
                        relation: Some(EdgeRelation::Traffic),
                        style: None,
                        iac_dependency: Some(true),
                        simulation_action: None,
                    });
                }
            }
        }

        // Attach Subnet/Node to referenced VpcId/SubnetId container
        if let Some(props) = entry.get("Properties").and_then(Value::as_object) {
            for ref_key in ["SubnetId", "VpcId"] {
                if let Some(target_logical) = props
                    .get(ref_key)
                    .and_then(|v| v.get("Ref"))
                    .and_then(Value::as_str)
                {
                    if let Some(target_id) = logical_to_id.get(target_logical) {
                        if container_ids.contains(target_id) {
                            if let Some(c) = containers.iter_mut().find(|c| c.id == *src_id) {
                                c.parent = Some(target_id.clone());
                            }
                            if let Some(n) = nodes.iter_mut().find(|n| n.id == *src_id) {
                                n.parent = Some(target_id.clone());
                            }
                        }
                    }
                }
            }
        }
    }

    let mapped_count = containers.len().saturating_sub(1) + nodes.len();
    let doc = ArchitectureDocument {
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
    };

    Ok(IacImportPreview {
        source_kind: if is_cdk {
            "cdk_cloudformation".to_string()
        } else {
            "cloudformation_template".to_string()
        },
        source_id: source_id.to_string(),
        document: doc,
        mapped_count,
        unknown_resources,
        warnings,
        validation: None,
        requires_approval: true,
    })
}
