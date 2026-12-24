//! Shared Terraform import state & HCL extraction helpers.

use std::collections::{BTreeMap, BTreeSet};

use crate::descriptors::AwsResourceKey;
use crate::model_helpers::{addr_is_resource, sanitize_stable_id};
use p2a_schema::model::{Edge, EdgeDirection, EdgeRelation};
pub(super) struct ParsedTfResource {
    pub(super) addr: String,
    pub(super) rtype: String,
    pub(super) rname: String,
    pub(super) is_data: bool,
    pub(super) attrs: BTreeMap<String, String>,
    pub(super) body: String,
}

pub(super) fn find_ref_addr<'a>(
    body: &str,
    addr_to_id: &'a BTreeMap<String, String>,
    key: AwsResourceKey,
) -> Option<(&'a str, String)> {
    for (addr, id) in addr_to_id {
        if addr_is_resource(addr, key) && body.contains(addr.as_str()) {
            return Some((addr.as_str(), id.clone()));
        }
    }
    None
}

pub(super) fn push_edge_once(
    edges: &mut Vec<Edge>,
    edge_seen: &mut BTreeSet<(String, String)>,
    from: &str,
    to: &str,
    label: Option<&str>,
    relation: EdgeRelation,
) {
    if from != to && edge_seen.insert((from.to_string(), to.to_string())) {
        edges.push(Edge {
            id: sanitize_stable_id("e_", &format!("{from}_{to}")),
            from: from.to_string(),
            to: to.to_string(),
            label: label.map(str::to_string),
            description: None,
            direction: EdgeDirection::OneWay,
            relation: Some(relation),
            style: None,
            iac_dependency: Some(true),
            simulation_action: None,
        });
    }
}

pub(super) fn extract_hcl_nested_str(body: &str, key: &str) -> Option<String> {
    for line in body.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(key) else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rhs) = rest.strip_prefix('=') else {
            continue;
        };
        let cleaned = rhs.trim().trim_end_matches(',').trim_matches('"').trim();
        if !cleaned.is_empty() {
            return Some(cleaned.to_string());
        }
    }
    None
}

pub(super) fn extract_hcl_nested_bool(body: &str, key: &str) -> Option<bool> {
    match extract_hcl_nested_str(body, key)?.as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

pub(super) fn extract_hcl_nested_u64(body: &str, key: &str) -> Option<u64> {
    extract_hcl_nested_str(body, key)?.parse::<u64>().ok()
}

pub(super) fn extract_hcl_nested_f64(body: &str, key: &str) -> Option<f64> {
    extract_hcl_nested_str(body, key)?.parse::<f64>().ok()
}

pub(super) fn extract_hcl_list(body: &str, key: &str) -> Vec<String> {
    let mut collecting = false;
    let mut buf = String::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if !collecting {
            let Some(rest) = trimmed.strip_prefix(key) else {
                continue;
            };
            let rest = rest.trim_start();
            let Some(rhs) = rest.strip_prefix('=') else {
                continue;
            };
            if let Some(idx) = rhs.find('[') {
                collecting = true;
                buf.push_str(&rhs[idx + 1..]);
                if buf.contains(']') {
                    break;
                }
            }
        } else {
            buf.push(' ');
            buf.push_str(trimmed);
            if trimmed.contains(']') {
                break;
            }
        }
    }
    let slice = buf.split(']').next().unwrap_or("");
    slice
        .split(',')
        .map(|s| s.trim().trim_matches('"').trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub(super) fn find_ref_addr_by_types<'a>(
    body: &str,
    addr_to_id: &'a BTreeMap<String, String>,
    tf_types: &[&str],
) -> Option<(&'a str, String)> {
    for (addr, id) in addr_to_id {
        let matches_ty = tf_types.iter().any(|ty| {
            addr.strip_prefix(ty)
                .is_some_and(|rest| rest.starts_with('.'))
        });
        if matches_ty && body.contains(addr.as_str()) {
            return Some((addr.as_str(), id.clone()));
        }
    }
    None
}
