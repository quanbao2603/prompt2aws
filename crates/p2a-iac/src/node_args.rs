//! Pure typed metadata & custom_args extraction helpers shared by all IaC emitters,
//! plus descriptor-to-import helpers.

use p2a_schema::Node;
use p2a_schema::NodeKind;
use serde_json::Value;

use crate::descriptors::{AwsResourceDescriptor, AwsResourceKey, ResourceKindClass};

pub(crate) fn node_val_arg(node: &Node, keys: &[&str]) -> Option<Value> {
    for k in keys {
        if let Some(v) = node.iac.as_ref().and_then(|s| s.custom_args.get(*k)) {
            return Some(v.clone());
        }
        if let Some(v) = node.metadata.get(*k) {
            return Some(v.clone());
        }
    }
    None
}

pub(crate) fn node_str_arg(node: &Node, keys: &[&str]) -> Option<String> {
    node_val_arg(node, keys)
        .and_then(|v| v.as_str().map(str::trim).map(str::to_string))
        .filter(|s| !s.is_empty())
}

pub(crate) fn node_str_arg_raw(node: &Node, keys: &[&str]) -> Option<String> {
    node_val_arg(node, keys)
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|s| !s.trim().is_empty())
}

pub(crate) fn node_bool_arg(node: &Node, keys: &[&str]) -> Option<bool> {
    for k in keys {
        if let Some(v) = node_val_arg(node, &[*k]) {
            if let Some(b) = v.as_bool() {
                return Some(b);
            }
            if let Some(s) = v.as_str() {
                if s.eq_ignore_ascii_case("true") {
                    return Some(true);
                }
                if s.eq_ignore_ascii_case("false") {
                    return Some(false);
                }
            }
        }
    }
    None
}

pub(crate) fn node_u64_arg(node: &Node, keys: &[&str]) -> Option<u64> {
    for k in keys {
        if let Some(v) = node_val_arg(node, &[*k]) {
            if let Some(n) = v.as_u64() {
                return Some(n);
            }
            if let Some(f) = v.as_f64() {
                if f.is_finite() && f >= 0.0 && f.fract() == 0.0 {
                    return Some(f as u64);
                }
            }
            if let Some(s) = v.as_str() {
                if let Ok(n) = s.trim().parse::<u64>() {
                    return Some(n);
                }
            }
        }
    }
    None
}

pub(crate) fn node_f64_arg(node: &Node, keys: &[&str]) -> Option<f64> {
    for k in keys {
        if let Some(v) = node_val_arg(node, &[*k]) {
            if let Some(f) = v.as_f64() {
                if f.is_finite() && f > 0.0 {
                    return Some(f);
                }
            }
            if let Some(s) = v.as_str() {
                if let Ok(f) = s.trim().parse::<f64>() {
                    if f.is_finite() && f > 0.0 {
                        return Some(f);
                    }
                }
            }
        }
    }
    None
}

pub(crate) fn node_str_list_arg(node: &Node, keys: &[&str]) -> Vec<String> {
    for k in keys {
        if let Some(v) = node_val_arg(node, &[*k]) {
            match v {
                Value::Array(arr) => {
                    let list: Vec<String> = arr
                        .into_iter()
                        .filter_map(|x| x.as_str().map(str::trim).map(str::to_string))
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !list.is_empty() {
                        return list;
                    }
                }
                Value::String(s) => {
                    let list: Vec<String> = s
                        .split(',')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(str::to_string)
                        .collect();
                    if !list.is_empty() {
                        return list;
                    }
                }
                _ => {}
            }
        }
    }
    Vec::new()
}

pub(crate) fn is_placeholder_value(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    s.starts_with('<')
        || s.ends_with('>')
        || lower == "placeholder"
        || lower == "guardrail_placeholder"
        || lower == "tbd"
        || lower == "todo"
        || lower == "none"
        || lower == "null"
        || lower == "changeme"
        || lower.starts_with("placeholder_")
        || lower.contains("example_placeholder")
}

/// Shared catalog descriptor for offline Terraform / CloudFormation resource imports.
#[derive(Debug, Clone)]
pub(crate) struct ImportedNodeSpec {
    pub(crate) slug: &'static str,
    pub(crate) entry_id: &'static str,
    pub(crate) category: &'static str,
    pub(crate) kind: NodeKind,
}

pub(crate) fn imported_node_spec(desc: &AwsResourceDescriptor) -> Option<ImportedNodeSpec> {
    let meta = desc.catalog_meta?;
    let ResourceKindClass::Node(ref kind) = desc.role else {
        return None;
    };
    Some(ImportedNodeSpec {
        slug: meta.slug,
        entry_id: meta.entry_id,
        category: meta.category,
        kind: kind.clone(),
    })
}

pub(crate) fn addr_is_resource(addr: &str, key: AwsResourceKey) -> bool {
    let ty = crate::descriptors::descriptor(key).tf_type;
    !ty.is_empty()
        && addr
            .strip_prefix(ty)
            .is_some_and(|rest| rest.starts_with('.'))
}

pub(crate) fn cfn_type_for_tf(tf_type: &str) -> Option<&'static str> {
    crate::descriptors::by_tf_type(tf_type).and_then(|d| d.cfn_type)
}

pub(crate) fn tf_type_from_cfn_meta(cfn_type: &str) -> Option<&'static str> {
    crate::descriptors::AWS_RESOURCE_DESCRIPTORS
        .iter()
        .find(|d| d.cfn_meta_to_tf_enabled && d.cfn_type == Some(cfn_type))
        .map(|d| d.tf_type)
}

pub(crate) fn is_bedrock_tf_type(tf_type: &str) -> bool {
    crate::descriptors::by_tf_type(tf_type).is_some_and(|d| d.is_bedrock_family)
}

pub(crate) fn is_iam_tf_type(tf_type: &str) -> bool {
    crate::descriptors::by_tf_type(tf_type).is_some_and(|d| d.is_iam_family)
}
