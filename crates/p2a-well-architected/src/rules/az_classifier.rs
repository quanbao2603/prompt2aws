//! Availability Zone & Multi-AZ placement resolution helper for ECS/EKS rules.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{Container, ContainerKind, EdgeRelation, Node};
use serde_json::Value;

use crate::rules::helpers::{meta_bool, meta_str, meta_u64};
use crate::rules::RuleEvalContext;

fn extract_str_list(val: &Value) -> Vec<String> {
    match val {
        Value::Array(arr) => arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        Value::String(s) => s
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn extract_subnet_refs(node: &Node) -> Vec<String> {
    for key in ["subnet_ids", "subnets"] {
        if let Some(val) = node.metadata.get(key) {
            let items = extract_str_list(val);
            if !items.is_empty() {
                return items;
            }
        }
    }
    for obj_key in ["vpc_config", "network_configuration"] {
        if let Some(obj) = node.metadata.get(obj_key).and_then(Value::as_object) {
            for key in ["subnet_ids", "subnets"] {
                if let Some(val) = obj.get(key) {
                    let items = extract_str_list(val);
                    if !items.is_empty() {
                        return items;
                    }
                }
            }
        }
    }
    Vec::new()
}

fn container_az_key(container: &Container, cmap: &BTreeMap<&str, &Container>) -> Option<String> {
    if let Some(az) = meta_str(&container.metadata, &["availability_zone", "az"])
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(az.to_ascii_lowercase());
    }
    if matches!(container.kind, ContainerKind::AvailabilityZone) {
        return Some(container.id.to_ascii_lowercase());
    }
    let mut cur = container.parent.as_deref();
    let mut depth = 0usize;
    while let Some(pid) = cur {
        if depth > 32 {
            break;
        }
        depth += 1;
        let Some(parent) = cmap.get(pid) else {
            break;
        };
        if let Some(az) = meta_str(&parent.metadata, &["availability_zone", "az"])
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(az.to_ascii_lowercase());
        }
        if matches!(parent.kind, ContainerKind::AvailabilityZone) {
            return Some(parent.id.to_ascii_lowercase());
        }
        cur = parent.parent.as_deref();
    }
    None
}

fn match_subnet_container<'a>(
    raw_ref: &str,
    cmap: &BTreeMap<&'a str, &'a Container>,
) -> Option<&'a Container> {
    let trimmed = raw_ref.trim().trim_matches('"');
    let stripped = trimmed
        .strip_prefix("aws_subnet.")
        .and_then(|s| s.strip_suffix(".id"))
        .unwrap_or(trimmed);
    let tf_prefixed = format!("tf_aws_subnet_{stripped}");
    cmap.values().copied().find(|c| {
        c.id == trimmed
            || c.id == stripped
            || c.id == tf_prefixed
            || c.iac
                .as_ref()
                .and_then(|i| i.resource_name.as_deref())
                .is_some_and(|rn| rn == stripped || rn == trimmed)
    })
}

/// Resolves the distinct Availability Zone count evidenced for `node` on `page_id`, if determinable.
pub(crate) fn resolved_node_az_count(
    ctx: &RuleEvalContext<'_>,
    page_id: &str,
    node: &Node,
) -> Option<u64> {
    if let Some(count) = meta_u64(&node.metadata, &["az_count", "availability_zone_count"]) {
        return Some(count);
    }
    if meta_bool(&node.metadata, &["multi_az"]) == Some(false) {
        return Some(1);
    }
    if let Some(az_val) = node.metadata.get("availability_zones") {
        let distinct: BTreeSet<String> = extract_str_list(az_val)
            .into_iter()
            .map(|s| s.to_ascii_lowercase())
            .collect();
        if !distinct.is_empty() {
            return Some(distinct.len() as u64);
        }
    }

    let cmap = ctx.container_maps.get(page_id);
    let subnet_refs = extract_subnet_refs(node);
    if !subnet_refs.is_empty() {
        if subnet_refs.len() == 1 {
            return Some(1);
        }
        if let Some(map) = cmap {
            let mut azs = BTreeSet::new();
            let mut resolved = 0usize;
            for r in &subnet_refs {
                if let Some(c) = match_subnet_container(r, map) {
                    if let Some(az) = container_az_key(c, map) {
                        azs.insert(az);
                        resolved += 1;
                    }
                }
            }
            if resolved == subnet_refs.len() && !azs.is_empty() {
                return Some(azs.len() as u64);
            }
            if azs.len() >= 2 {
                return Some(azs.len() as u64);
            }
        }
        return None;
    }

    let map = cmap?;
    let mut azs = BTreeSet::new();
    if let Some(pid) = node.parent.as_deref() {
        if let Some(parent) = map.get(pid) {
            if let Some(az) = container_az_key(parent, map) {
                azs.insert(az);
            }
        }
    }

    let nodes_by_id: BTreeMap<&str, &Node> = ctx
        .nodes_on_page(page_id)
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    for edge in ctx.edges_on_page(page_id) {
        if edge.from != node.id {
            continue;
        }
        if let Some(target_c) = map.get(edge.to.as_str()) {
            if matches!(
                target_c.kind,
                ContainerKind::AvailabilityZone
                    | ContainerKind::PublicSubnet
                    | ContainerKind::PrivateSubnet
            ) {
                if let Some(az) = container_az_key(target_c, map) {
                    azs.insert(az);
                }
            }
        } else if edge.relation == Some(EdgeRelation::Deploy) {
            if let Some(target_n) = nodes_by_id.get(edge.to.as_str()) {
                if let Some(pid) = target_n.parent.as_deref() {
                    if let Some(parent) = map.get(pid) {
                        if let Some(az) = container_az_key(parent, map) {
                            azs.insert(az);
                        }
                    }
                }
            }
        }
    }

    if azs.is_empty() {
        None
    } else {
        Some(azs.len() as u64)
    }
}
