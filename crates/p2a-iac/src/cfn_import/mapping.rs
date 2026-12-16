use std::collections::BTreeMap;

use p2a_schema::model::ContainerKind;
use p2a_security_core::Redactor;
use serde_json::{json, Map, Value};

use crate::descriptors::{by_cfn_type, imported_node_spec, AwsResourceKey, ResourceKindClass};
use crate::model_helpers::ImportedNodeSpec;

pub(super) enum CfnMapping {
    Container(ContainerKind),
    Node(ImportedNodeSpec),
}

pub(super) fn map_cfn_type(cfn_type: &str, props: &Value) -> Option<CfnMapping> {
    let desc = by_cfn_type(cfn_type).filter(|d| d.cfn_importable)?;
    match desc.role {
        ResourceKindClass::Container(ref ckind) => {
            if desc.key == AwsResourceKey::Subnet {
                let kind =
                    if props.get("MapPublicIpOnLaunch").and_then(Value::as_bool) == Some(true) {
                        ContainerKind::PublicSubnet
                    } else {
                        ContainerKind::PrivateSubnet
                    };
                Some(CfnMapping::Container(kind))
            } else {
                Some(CfnMapping::Container(ckind.clone()))
            }
        }
        ResourceKindClass::Node(_) => imported_node_spec(desc).map(CfnMapping::Node),
        ResourceKindClass::CompanionOnly | ResourceKindClass::UtilityDataSource => None,
    }
}

pub(super) fn collect_intrinsics(val: &Value, out: &mut Vec<Value>, depth: usize) {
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

pub(super) fn build_cfn_metadata(
    logical_id: &str,
    rtype: &str,
    entry: &Value,
    props: &Value,
    redactor: &Redactor,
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

    enrich_serverless_cfn_metadata(rtype, props, &mut metadata, redactor);
    super::edge::enrich_cfn_edge_genai_metadata(rtype, props, &mut metadata, redactor);
    metadata
}

fn enrich_serverless_cfn_metadata(
    rtype: &str,
    props: &Value,
    metadata: &mut BTreeMap<String, Value>,
    redactor: &Redactor,
) {
    let mut consumed_keys: Vec<&str> = Vec::new();
    let desc = by_cfn_type(rtype);
    let mappings: &[(&str, &str)] = desc
        .map(|d| d.default_resource_props.cfn_metadata_map)
        .unwrap_or(&[]);

    for (cfn_k, norm_k) in mappings {
        if let Some(v) = props.get(*cfn_k) {
            let mut cloned = v.clone();
            redactor.redact_json_value(&mut cloned);
            metadata.insert((*norm_k).to_string(), cloned);
            consumed_keys.push(*cfn_k);
        }
    }
    if desc.is_some_and(|d| d.key == AwsResourceKey::SsmParameter) {
        if let Some(val) = props.get("Value") {
            let mut cloned = val.clone();
            redactor.redact_json_value(&mut cloned);
            if cloned.is_string() {
                metadata.insert("value_ref".to_string(), json!("[REDACTED_SSM_VALUE]"));
            } else {
                metadata.insert("value_ref".to_string(), cloned);
            }
            consumed_keys.push("Value");
        }
    }

    if !mappings.is_empty() {
        if let Some(obj) = props.as_object() {
            let mut opaque = Map::new();
            for (k, v) in obj {
                if !consumed_keys.contains(&k.as_str()) {
                    let mut cloned = v.clone();
                    redactor.redact_json_value(&mut cloned);
                    opaque.insert(k.clone(), cloned);
                }
            }
            if !opaque.is_empty() {
                metadata.insert("opaque_properties".to_string(), Value::Object(opaque));
            }
        }
    }
}

pub(super) fn extract_depends_on(entry: &Value) -> Vec<String> {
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
