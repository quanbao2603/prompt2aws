//! Pure offline CloudFormation & synthesized AWS CDK template importer (`ECA-4`, §6 C3).
//!
//! Preserves Logical ID, Resource Type, `DependsOn`, nested stack boundaries, Parameter refs,
//! and unresolved intrinsic functions (`Ref`, `Fn::GetAtt`, `Fn::Sub`, etc.) as opaque metadata.

mod builder;
mod edge;
mod genai_containers;
mod mapping;
mod posture;
mod posture_companions;

use std::collections::BTreeMap;

use p2a_schema::layout::LayoutOverrides;
use p2a_schema::model::{
    ArchitectureDocument, ArchitecturePage, Container, DocumentMeta, Edge, FlowDirection, Node,
    Topology,
};
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::projection::PageProjections;
use serde_json::Value;

use crate::hcl_validate::MAX_HCL_BYTES;
use crate::model_helpers::sanitize_stable_id;
use crate::tf_import::IacImportPreview;
use crate::IacError;
use builder::CfnImportBuilder;

pub const MAX_CFN_RESOURCES: usize = 500;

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
        .or_else(|_| {
            let opts = serde_saphyr::options! {
                local_tags_as_maps: true,
                strict_booleans: true,
                budget: serde_saphyr::budget! {
                    max_depth: 64,
                    max_documents: 1,
                },
            };
            serde_saphyr::from_str_with_options(template_text, opts).map(|mut val| {
                normalize_cfn_shorthand_tags(&mut val, 0);
                val
            })
        })
        .map_err(|e| IacError::ParseError {
            format: "CloudFormation YAML/JSON",
            reason: e.to_string(),
        })
}

fn cfn_shorthand_to_canonical(tag: &str) -> Option<&'static str> {
    match tag {
        "GetAtt" => Some("Fn::GetAtt"),
        "Sub" => Some("Fn::Sub"),
        "Join" => Some("Fn::Join"),
        "If" => Some("Fn::If"),
        "Select" => Some("Fn::Select"),
        "Split" => Some("Fn::Split"),
        "Base64" => Some("Fn::Base64"),
        "FindInMap" => Some("Fn::FindInMap"),
        "GetAZs" => Some("Fn::GetAZs"),
        "ImportValue" => Some("Fn::ImportValue"),
        "Cidr" => Some("Fn::Cidr"),
        "And" => Some("Fn::And"),
        "Equals" => Some("Fn::Equals"),
        "Not" => Some("Fn::Not"),
        "Or" => Some("Fn::Or"),
        "Transform" => Some("Fn::Transform"),
        _ => None,
    }
}

fn normalize_cfn_shorthand_tags(val: &mut Value, depth: usize) {
    if depth > 64 {
        return;
    }
    match val {
        Value::Object(map) => {
            if map.len() == 1 {
                if let Some((raw_key, _)) = map.iter().next() {
                    if let Some(canonical_key) = cfn_shorthand_to_canonical(raw_key.as_str()) {
                        let key_owned = raw_key.clone();
                        if let Some(mut inner) = map.remove(&key_owned) {
                            normalize_cfn_shorthand_tags(&mut inner, depth + 1);
                            if canonical_key == "Fn::GetAtt" {
                                if let Some(s) = inner.as_str() {
                                    if let Some((lid, attr)) = s.split_once('.') {
                                        inner = Value::Array(vec![
                                            Value::String(lid.to_string()),
                                            Value::String(attr.to_string()),
                                        ]);
                                    }
                                }
                            }
                            map.insert(canonical_key.to_string(), inner);
                            return;
                        }
                    }
                }
            }
            for child in map.values_mut() {
                normalize_cfn_shorthand_tags(child, depth + 1);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                normalize_cfn_shorthand_tags(item, depth + 1);
            }
        }
        _ => {}
    }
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
