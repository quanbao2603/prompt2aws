//! Security pillar (`SEC-*`) deterministic Auto-Fix proposals.

use std::collections::{BTreeMap, HashSet};

use p2a_schema::patch::TopologyOperation;
use p2a_schema::{ArchitecturePage, Container, ContainerKind};
use serde_json::json;

use crate::autofix::{
    collect_page_entity_ids, merge_node_metadata_op, next_unique_id, AutoFixContext, AutoFixPlan,
};
use crate::error::WellArchitectedError;
use crate::rules::helpers::container_ancestors_public;

pub(crate) fn fix_public_database(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, node) = ctx.target_node()?;
    let cmap: BTreeMap<&str, &Container> = page
        .topology
        .containers
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();

    let in_public = container_ancestors_public(node.parent.as_deref(), &cmap);
    let already_in_private_subnet = !in_public
        && has_ancestor_kind(node.parent.as_deref(), &cmap, &ContainerKind::PrivateSubnet);

    let mut ops = Vec::new();
    let mut moved_to_subnet: Option<String> = None;

    if !already_in_private_subnet {
        let mut existing_ids = collect_page_entity_ids(page);
        let db_vpc_id =
            find_ancestor_id_of_kind(node.parent.as_deref(), &cmap, &ContainerKind::Vpc);

        let target_subnet_id = if let Some(vpc_id) = db_vpc_id {
            if let Some(sub) = find_private_subnet_in_vpc(page, vpc_id, &cmap) {
                sub.id.clone()
            } else {
                let sub_id = next_unique_id("private_subnet_db", &mut existing_ids);
                ops.push(TopologyOperation::AddContainer {
                    container: new_container(
                        sub_id.clone(),
                        ContainerKind::PrivateSubnet,
                        "Private Subnet (DB)",
                        Some(vpc_id.to_string()),
                    ),
                });
                sub_id
            }
        } else if let Some(existing_vpc) = find_valid_vpc(page, &cmap) {
            if let Some(sub) = find_private_subnet_in_vpc(page, &existing_vpc.id, &cmap) {
                sub.id.clone()
            } else {
                let sub_id = next_unique_id("private_subnet_db", &mut existing_ids);
                ops.push(TopologyOperation::AddContainer {
                    container: new_container(
                        sub_id.clone(),
                        ContainerKind::PrivateSubnet,
                        "Private Subnet (DB)",
                        Some(existing_vpc.id.clone()),
                    ),
                });
                sub_id
            }
        } else {
            let vpc_parent = resolve_vpc_parent(page, &cmap);
            let vpc_id = next_unique_id("vpc_private", &mut existing_ids);
            ops.push(TopologyOperation::AddContainer {
                container: new_container(
                    vpc_id.clone(),
                    ContainerKind::Vpc,
                    "Private VPC",
                    vpc_parent,
                ),
            });
            let sub_id = next_unique_id("private_subnet_db", &mut existing_ids);
            ops.push(TopologyOperation::AddContainer {
                container: new_container(
                    sub_id.clone(),
                    ContainerKind::PrivateSubnet,
                    "Private Subnet (DB)",
                    Some(vpc_id),
                ),
            });
            sub_id
        };

        if node.parent.as_deref() != Some(target_subnet_id.as_str()) {
            ops.push(TopologyOperation::MoveNodeParent {
                id: node.id.clone(),
                parent: Some(target_subnet_id.clone()),
            });
        }
        moved_to_subnet = Some(target_subnet_id);
    }

    ops.push(merge_node_metadata_op(
        node,
        &[("publicly_accessible", json!(false))],
    ));

    let summary = match moved_to_subnet {
        Some(sub_id) => format!(
            "Move database '{}' into private subnet '{}' and set publicly_accessible = false",
            node.label, sub_id
        ),
        None => format!(
            "Set publicly_accessible = false on database '{}'",
            node.label
        ),
    };

    Ok(ctx.build_plan(
        &page.id,
        summary,
        "Isolates database workloads inside a private VPC subnet and disables public endpoint assignment.".to_string(),
        ops,
    ))
}

pub(crate) fn fix_s3_public_access(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, node) = ctx.target_node()?;
    let mut updates = vec![("public_access_block", json!(true))];
    if node.metadata.contains_key("block_public_access") {
        updates.push(("block_public_access", json!(true)));
    }
    let op = merge_node_metadata_op(node, &updates);
    Ok(ctx.build_plan(
        &page.id,
        format!("Enable S3 Block Public Access on '{}'", node.label),
        "Prevents accidental public read/write exposure via bucket ACLs or policies.".to_string(),
        vec![op],
    ))
}

pub(crate) fn fix_encryption_at_rest(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, node) = ctx.target_node()?;
    let mut updates = vec![
        ("storage_encrypted", json!(true)),
        ("encrypted", json!(true)),
    ];
    if node.metadata.contains_key("kms_encrypted") {
        updates.push(("kms_encrypted", json!(true)));
    }
    let op = merge_node_metadata_op(node, &updates);
    Ok(ctx.build_plan(
        &page.id,
        format!("Enable encryption at rest on '{}'", node.label),
        "Protects stored data at rest using AWS KMS or AWS-managed encryption keys.".to_string(),
        vec![op],
    ))
}

pub(crate) fn fix_tls_in_transit(
    ctx: &AutoFixContext<'_>,
) -> Result<AutoFixPlan, WellArchitectedError> {
    let (page, node) = ctx.target_node()?;
    let op = merge_node_metadata_op(
        node,
        &[("https_only", json!(true)), ("tls_enabled", json!(true))],
    );
    Ok(ctx.build_plan(
        &page.id,
        format!("Enforce HTTPS/TLS in transit on '{}'", node.label),
        "Encrypts client and edge traffic in transit using TLS 1.2+ with HTTP->HTTPS redirect."
            .to_string(),
        vec![op],
    ))
}

fn new_container(
    id: String,
    kind: ContainerKind,
    label: &str,
    parent: Option<String>,
) -> Container {
    Container {
        id,
        kind,
        label: label.to_string(),
        subtitle: None,
        parent,
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    }
}

fn find_ancestor_id_of_kind<'a>(
    start_parent: Option<&'a str>,
    cmap: &BTreeMap<&'a str, &'a Container>,
    target_kind: &ContainerKind,
) -> Option<&'a str> {
    let mut visited = HashSet::new();
    let mut cur = start_parent;
    while let Some(cid) = cur {
        if !visited.insert(cid) {
            break;
        }
        let container = cmap.get(cid)?;
        if &container.kind == target_kind {
            return Some(container.id.as_str());
        }
        cur = container.parent.as_deref();
    }
    None
}

fn has_ancestor_kind(
    start_parent: Option<&str>,
    cmap: &BTreeMap<&str, &Container>,
    target_kind: &ContainerKind,
) -> bool {
    find_ancestor_id_of_kind(start_parent, cmap, target_kind).is_some()
}

fn has_specific_ancestor(
    start_parent: Option<&str>,
    cmap: &BTreeMap<&str, &Container>,
    ancestor_id: &str,
) -> bool {
    let mut visited = HashSet::new();
    let mut cur = start_parent;
    while let Some(cid) = cur {
        if cid == ancestor_id {
            return true;
        }
        if !visited.insert(cid) {
            break;
        }
        let Some(container) = cmap.get(cid) else {
            break;
        };
        cur = container.parent.as_deref();
    }
    false
}

fn find_private_subnet_in_vpc<'a>(
    page: &'a ArchitecturePage,
    vpc_id: &str,
    cmap: &BTreeMap<&'a str, &'a Container>,
) -> Option<&'a Container> {
    page.topology.containers.iter().find(|c| {
        matches!(c.kind, ContainerKind::PrivateSubnet)
            && has_specific_ancestor(c.parent.as_deref(), cmap, vpc_id)
            && !container_ancestors_public(Some(c.id.as_str()), cmap)
    })
}

fn find_valid_vpc<'a>(
    page: &'a ArchitecturePage,
    cmap: &BTreeMap<&'a str, &'a Container>,
) -> Option<&'a Container> {
    page.topology.containers.iter().find(|c| {
        matches!(c.kind, ContainerKind::Vpc)
            && !container_ancestors_public(Some(c.id.as_str()), cmap)
    })
}

fn resolve_vpc_parent(
    page: &ArchitecturePage,
    cmap: &BTreeMap<&str, &Container>,
) -> Option<String> {
    for preferred in [
        ContainerKind::Region,
        ContainerKind::AwsAccount,
        ContainerKind::AwsCloud,
    ] {
        if let Some(hit) =
            page.topology.containers.iter().find(|c| {
                c.kind == preferred && !container_ancestors_public(Some(c.id.as_str()), cmap)
            })
        {
            return Some(hit.id.clone());
        }
    }
    None
}
