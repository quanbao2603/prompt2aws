//! Shared pure topology, container, AZ, peer-lookup, and argument helpers across IaC emitters and importers.
//!
//! Keeps `cfn_emit`, `cdk_emit`, `tf_import`, and `cfn_import` strictly decoupled from `hcl_emit`.

use std::collections::BTreeMap;

use p2a_schema::model::{
    ArchitecturePage, AwsResourceRef, CatalogEntryKind, CatalogRef, Container, ContainerIacSlot,
    ContainerKind, EdgeRelation, Node, NodeIacSlot,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(crate) const ROOT_AWS_CLOUD_ID: &str = "aws_cloud";

/// Shared peer lookup bundle for connected-resource graph resolution across all IaC emitters.
pub(crate) struct PeerLookup<'a> {
    pub(crate) page: &'a ArchitecturePage,
    pub(crate) node_tf_type: &'a BTreeMap<String, String>,
    pub(crate) ref_by_id: &'a BTreeMap<String, String>,
}

/// Parameter bundle for building imported `Container` or `Node` records without wide arg lists.
pub(crate) struct ImportedElementInput<'a> {
    pub(crate) id: String,
    pub(crate) label: &'a str,
    pub(crate) resource_type: &'a str,
    pub(crate) metadata: BTreeMap<String, Value>,
    pub(crate) aws_ref: Option<AwsResourceRef>,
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
    if out.len() <= 64 {
        return out;
    }
    let mut h = Sha256::new();
    h.update(prefix.as_bytes());
    h.update(b":");
    h.update(raw.as_bytes());
    let digest = hex::encode(h.finalize());
    let head: String = out.chars().take(55).collect();
    format!("{head}_{}", &digest[..8])
}

pub(crate) fn build_root_cloud_container(label: &str, source_id: &str) -> Container {
    Container {
        id: ROOT_AWS_CLOUD_ID.to_string(),
        kind: ContainerKind::AwsCloud,
        label: label.to_string(),
        subtitle: Some(source_id.to_string()),
        parent: None,
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    }
}

pub(crate) fn build_imported_container(
    kind: ContainerKind,
    input: ImportedElementInput<'_>,
) -> Container {
    Container {
        id: input.id,
        kind,
        label: input.label.to_string(),
        subtitle: Some(input.resource_type.to_string()),
        parent: Some(ROOT_AWS_CLOUD_ID.to_string()),
        icon_ref: None,
        border_style: None,
        metadata: input.metadata,
        iac: Some(ContainerIacSlot {
            resource_type: Some(input.resource_type.to_string()),
            resource_name: Some(input.label.to_string()),
            custom_args: BTreeMap::new(),
        }),
        aws_ref: input.aws_ref,
    }
}

pub(crate) fn build_imported_node(spec: ImportedNodeSpec, input: ImportedElementInput<'_>) -> Node {
    Node {
        id: input.id,
        kind: spec.kind,
        label: input.label.to_string(),
        subtitle: Some(input.resource_type.to_string()),
        parent: Some(ROOT_AWS_CLOUD_ID.to_string()),
        catalog_ref: Some(CatalogRef {
            catalog_id: "aws-icons".to_string(),
            entry_id: spec.entry_id.to_string(),
            kind: CatalogEntryKind::Service,
            category: Some(spec.category.to_string()),
            slug: spec.slug.to_string(),
            asset: None,
            service_entry_id: None,
            aliases: Vec::new(),
            catalog_content_hash: None,
        }),
        icon_ref: None,
        metadata: input.metadata,
        iac: Some(NodeIacSlot {
            resource_type: Some(input.resource_type.to_string()),
            resource_name: Some(input.label.to_string()),
            custom_args: BTreeMap::new(),
        }),
        pricing: None,
        simulation: None,
        aws_ref: input.aws_ref,
        custom_data: BTreeMap::new(),
    }
}

pub(crate) fn find_ancestor_vpc<'a>(
    parent: &'a Option<String>,
    containers: &'a [Container],
) -> Option<&'a str> {
    find_ancestor_by_kind(parent, containers, |k| *k == ContainerKind::Vpc)
}

pub(crate) fn find_ancestor_subnet<'a>(
    parent: &'a Option<String>,
    containers: &'a [Container],
) -> Option<&'a str> {
    find_ancestor_by_kind(parent, containers, |k| {
        matches!(
            k,
            ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet
        )
    })
}

pub(crate) fn find_ancestor_sg<'a>(
    parent: &'a Option<String>,
    containers: &'a [Container],
) -> Option<&'a str> {
    find_ancestor_by_kind(parent, containers, |k| *k == ContainerKind::SecurityGroup)
}

fn find_ancestor_by_kind<'a>(
    parent: &'a Option<String>,
    containers: &'a [Container],
    pred: impl Fn(&ContainerKind) -> bool,
) -> Option<&'a str> {
    let mut cur = parent.as_deref();
    for _ in 0..16 {
        let id = cur?;
        let found = containers.iter().find(|c| c.id == id)?;
        if pred(&found.kind) {
            return Some(found.id.as_str());
        }
        cur = found.parent.as_deref();
    }
    None
}

pub(crate) fn resolve_subnet_hcl_az(c: &Container, containers: &[Container]) -> Option<String> {
    if let Some(az) = c
        .metadata
        .get("availability_zone")
        .or_else(|| c.metadata.get("az"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !is_placeholder_value(s))
    {
        return Some(az.to_string());
    }
    let mut cur = c.parent.as_deref();
    for _ in 0..16 {
        let id = cur?;
        let found = containers.iter().find(|item| item.id == id)?;
        if found.kind == ContainerKind::AvailabilityZone {
            if let Some(az) = found
                .metadata
                .get("availability_zone")
                .or_else(|| found.metadata.get("az"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !is_placeholder_value(s))
            {
                return Some(az.to_string());
            }
            if looks_like_aws_az(&found.label) {
                return Some(found.label.trim().to_string());
            }
            return None;
        }
        cur = found.parent.as_deref();
    }
    None
}

pub(crate) fn resolve_subnet_az_key(c: &Container, containers: &[Container]) -> Option<String> {
    if let Some(az) = resolve_subnet_hcl_az(c, containers) {
        return Some(az);
    }
    let mut cur = c.parent.as_deref();
    for _ in 0..16 {
        let id = cur?;
        let found = containers.iter().find(|item| item.id == id)?;
        if found.kind == ContainerKind::AvailabilityZone {
            return Some(found.id.clone());
        }
        cur = found.parent.as_deref();
    }
    None
}

fn looks_like_aws_az(raw: &str) -> bool {
    let s = raw.trim();
    let bytes = s.as_bytes();
    bytes.len() >= 9
        && s.contains('-')
        && bytes.last().is_some_and(|b| b.is_ascii_lowercase())
        && bytes
            .iter()
            .rev()
            .nth(1)
            .is_some_and(|b| b.is_ascii_digit())
}

pub(crate) fn find_connected_peer<'a>(
    lookup: &PeerLookup<'a>,
    node_id: &str,
    target_tf_type: &str,
    prefer_outgoing: bool,
) -> Option<(&'a Node, &'a str)> {
    let mut candidates: Vec<&str> = Vec::new();
    for e in &lookup.page.topology.edges {
        if e.from == node_id
            && lookup.node_tf_type.get(&e.to).map(String::as_str) == Some(target_tf_type)
        {
            candidates.push(e.to.as_str());
        } else if !prefer_outgoing
            && e.to == node_id
            && lookup.node_tf_type.get(&e.from).map(String::as_str) == Some(target_tf_type)
        {
            candidates.push(e.from.as_str());
        }
    }
    if candidates.is_empty() && prefer_outgoing {
        for e in &lookup.page.topology.edges {
            if e.to == node_id
                && lookup.node_tf_type.get(&e.from).map(String::as_str) == Some(target_tf_type)
            {
                candidates.push(e.from.as_str());
            }
        }
    }
    let peer_id = candidates.into_iter().next()?;
    let peer_node = lookup
        .page
        .topology
        .nodes
        .iter()
        .find(|n| n.id == peer_id)?;
    let peer_ref = lookup.ref_by_id.get(peer_id).map(String::as_str)?;
    Some((peer_node, peer_ref))
}

pub(crate) fn find_auth_peer<'a>(
    lookup: &PeerLookup<'a>,
    node_id: &str,
    target_tf_type: &str,
) -> Option<(&'a Node, &'a str)> {
    for e in &lookup.page.topology.edges {
        if e.relation != Some(EdgeRelation::Auth) {
            continue;
        }
        let peer_id = if e.from == node_id {
            e.to.as_str()
        } else if e.to == node_id {
            e.from.as_str()
        } else {
            continue;
        };
        if lookup.node_tf_type.get(peer_id).map(String::as_str) == Some(target_tf_type) {
            let peer_node = lookup
                .page
                .topology
                .nodes
                .iter()
                .find(|n| n.id == peer_id)?;
            let peer_ref = lookup.ref_by_id.get(peer_id).map(String::as_str)?;
            return Some((peer_node, peer_ref));
        }
    }
    None
}

pub(crate) fn has_connected_type(
    page: &ArchitecturePage,
    node_tf_type: &BTreeMap<String, String>,
    node_id: &str,
    target_tf_type: &str,
) -> bool {
    page.topology.edges.iter().any(|e| {
        let peer = if e.from == node_id {
            e.to.as_str()
        } else if e.to == node_id {
            e.from.as_str()
        } else {
            return false;
        };
        node_tf_type.get(peer).map(String::as_str) == Some(target_tf_type)
    })
}

pub(crate) fn has_alarm_trigger_evidence(page: &ArchitecturePage, rule_node: &Node) -> bool {
    let text = format!(
        "{} {}",
        rule_node.label.to_ascii_lowercase(),
        rule_node
            .subtitle
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase()
    );
    if text.contains("alarm") {
        return true;
    }
    page.topology.edges.iter().any(|e| {
        e.to == rule_node.id
            && (e
                .label
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .contains("alarm")
                || e.description
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .contains("alarm"))
    })
}

pub(crate) fn find_alarm_lambda_ref(
    lookup: &PeerLookup<'_>,
    alarm_node: &Node,
    lambda_tf_type: &str,
    log_group_tf_type: &str,
) -> Option<String> {
    let mut direct_logs = Vec::new();
    for e in &lookup.page.topology.edges {
        let peer = if e.from == alarm_node.id {
            &e.to
        } else if e.to == alarm_node.id {
            &e.from
        } else {
            continue;
        };
        if lookup.node_tf_type.get(peer).map(String::as_str) == Some(lambda_tf_type) {
            return lookup.ref_by_id.get(peer).cloned();
        }
        if lookup.node_tf_type.get(peer).map(String::as_str) == Some(log_group_tf_type) {
            direct_logs.push(peer.as_str());
        }
    }
    for log_id in direct_logs {
        for e in &lookup.page.topology.edges {
            let peer = if e.from == log_id {
                &e.to
            } else if e.to == log_id {
                &e.from
            } else {
                continue;
            };
            if lookup.node_tf_type.get(peer).map(String::as_str) == Some(lambda_tf_type) {
                return lookup.ref_by_id.get(peer).cloned();
            }
        }
    }
    None
}

pub(crate) use crate::node_args::{
    addr_is_resource, cfn_type_for_tf, is_bedrock_tf_type, is_iam_tf_type, is_placeholder_value,
    node_bool_arg, node_f64_arg, node_str_arg, node_str_arg_raw, node_str_list_arg, node_u64_arg,
    node_val_arg, tf_type_from_cfn_meta, ImportedNodeSpec,
};

pub(crate) fn hcl_ident(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().max(1));
    for (idx, ch) in raw.chars().enumerate() {
        let ok = ch.is_ascii_alphanumeric() || ch == '_' || ch == '-';
        if idx == 0 {
            out.push(if ch.is_ascii_alphabetic() || ch == '_' {
                ch.to_ascii_lowercase()
            } else {
                'r'
            });
        } else {
            out.push(if ok { ch.to_ascii_lowercase() } else { '_' });
        }
    }
    if out.is_empty() {
        out.push_str("res");
    }
    out
}
