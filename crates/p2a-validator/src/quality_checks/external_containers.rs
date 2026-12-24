use std::collections::HashSet;

use p2a_schema::{
    is_aws_catalog_id, Container, ContainerKind, EdgeDirection, Node, NodeKind, ValidationIssue,
    ValidationReport,
};

use crate::codes::validator_codes;
use crate::context::PageContext;

fn is_aws_infra_container_kind(kind: &ContainerKind) -> bool {
    matches!(
        kind,
        ContainerKind::AwsCloud
            | ContainerKind::AwsAccount
            | ContainerKind::Region
            | ContainerKind::Vpc
            | ContainerKind::AvailabilityZone
            | ContainerKind::PublicSubnet
            | ContainerKind::PrivateSubnet
            | ContainerKind::SecurityGroup
            | ContainerKind::AutoScalingGroup
    )
}

fn is_aws_effective_kind_str(kind: &str) -> bool {
    matches!(
        kind,
        "aws_cloud"
            | "aws_account"
            | "region"
            | "vpc"
            | "availability_zone"
            | "public_subnet"
            | "private_subnet"
            | "security_group"
            | "auto_scaling_group"
    )
}

/// Classifies external/actor nodes using the canonical node-kind and `general-icons:users` taxonomy.
pub(super) fn is_external_or_actor_node(node: &Node) -> bool {
    matches!(
        node.kind,
        NodeKind::Actor | NodeKind::ExternalSystem | NodeKind::TrafficSource
    ) || node
        .catalog_ref
        .as_ref()
        .is_some_and(|c| c.entry_id == "resource:general-icons:users" || c.slug == "users")
}

fn enclosing_aws_infra_container<'a>(
    ctx: &PageContext<'a>,
    start_parent: Option<&str>,
) -> Option<&'a Container> {
    let mut visited = HashSet::new();
    let mut current = start_parent;
    while let Some(cid) = current {
        if !visited.insert(cid) {
            break;
        }
        let container = ctx.containers.get(cid)?;
        if is_aws_infra_container_kind(&container.kind) {
            return Some(container);
        }
        current = container.parent.as_deref();
    }
    None
}

fn is_aws_node(ctx: &PageContext<'_>, node: &Node) -> bool {
    if is_external_or_actor_node(node) {
        return false;
    }
    if is_aws_effective_kind_str(ctx.effective_parent_kind(node.parent.as_deref())) {
        return true;
    }
    if node.catalog_ref.as_ref().is_some_and(|cref| {
        is_aws_catalog_id(&cref.catalog_id)
            && cref.category.as_deref() != Some("general-icons")
            && !cref.entry_id.contains(":general-icons:")
    }) {
        return true;
    }
    node.kind == NodeKind::Service
        && node
            .icon_ref
            .as_ref()
            .is_some_and(|ir| ir.namespace.starts_with("aws"))
}

fn is_aws_endpoint(ctx: &PageContext<'_>, endpoint_id: &str) -> bool {
    if let Some(node) = ctx.nodes.get(endpoint_id) {
        return is_aws_node(ctx, node);
    }
    ctx.containers.get(endpoint_id).is_some_and(|c| {
        is_aws_effective_kind_str(c.kind.as_str())
            || is_aws_effective_kind_str(ctx.effective_parent_kind(c.parent.as_deref()))
    })
}

fn has_ancestor_container(
    ctx: &PageContext<'_>,
    start_parent: Option<&str>,
    target_id: &str,
) -> bool {
    let mut visited = HashSet::new();
    let mut current = start_parent;
    while let Some(cid) = current {
        if cid == target_id {
            return true;
        }
        if !visited.insert(cid) {
            break;
        }
        current = ctx.containers.get(cid).and_then(|c| c.parent.as_deref());
    }
    false
}

fn classify_external_node_aws_flow(ctx: &PageContext<'_>, node_id: &str) -> (usize, usize) {
    let (mut into_aws, mut from_aws) = (0usize, 0usize);
    for edge in &ctx.page.topology.edges {
        if edge.from == edge.to {
            continue;
        }
        let out_to_aws = edge.from == node_id && is_aws_endpoint(ctx, edge.to.as_str());
        let in_from_aws = edge.to == node_id && is_aws_endpoint(ctx, edge.from.as_str());
        if !out_to_aws && !in_from_aws {
            continue;
        }
        match edge.direction {
            EdgeDirection::OneWay => {
                into_aws += usize::from(out_to_aws);
                from_aws += usize::from(in_from_aws);
            }
            EdgeDirection::Bidirectional | EdgeDirection::None => {
                into_aws += 1;
                from_aws += 1;
            }
        }
    }
    (into_aws, from_aws)
}

pub(super) fn check_mixed_external_containers(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    for (idx, container) in ctx.page.topology.containers.iter().enumerate() {
        let is_candidate = match &container.kind {
            ContainerKind::ExternalZone => {
                !is_aws_effective_kind_str(ctx.effective_parent_kind(container.parent.as_deref()))
            }
            ContainerKind::ComponentGroup | ContainerKind::Custom(_) => container.parent.is_none(),
            _ => false,
        };
        if !is_candidate {
            continue;
        }
        let has_aws_subcontainer = ctx.page.topology.containers.iter().any(|other| {
            other.id != container.id
                && is_aws_effective_kind_str(other.kind.as_str())
                && has_ancestor_container(ctx, other.parent.as_deref(), &container.id)
        });
        if has_aws_subcontainer {
            continue;
        }
        let descendants: Vec<&Node> = ctx
            .page
            .topology
            .nodes
            .iter()
            .filter(|n| has_ancestor_container(ctx, n.parent.as_deref(), &container.id))
            .collect();
        if descendants.len() < 2
            || descendants
                .iter()
                .any(|n| n.kind == NodeKind::Service && is_aws_node(ctx, n))
        {
            continue;
        }

        let mut sources: Vec<&str> = Vec::new();
        let mut sinks: Vec<&str> = Vec::new();
        for node in descendants {
            if is_aws_node(ctx, node) {
                continue;
            }
            let (into_aws, from_aws) = classify_external_node_aws_flow(ctx, node.id.as_str());
            if into_aws >= 1 && from_aws == 0 {
                sources.push(node.id.as_str());
            } else if from_aws >= 1 && into_aws == 0 {
                sinks.push(node.id.as_str());
            }
        }
        if !sources.is_empty() && !sinks.is_empty() {
            report.push(ValidationIssue::warning(
                validator_codes::BP_MIXED_EXTERNAL_CONTAINER,
                format!("{page_path}.topology.containers[{idx}]"),
                format!(
                    "external container '{}' ('{}') mixes inbound source node(s) [{}] with downstream sink node(s) [{}]; consider separating entry triggers from downstream sinks",
                    container.id,
                    container.label,
                    sources.join(", "),
                    sinks.join(", ")
                ),
            ));
        }
    }
}

/// Warns when external/actor nodes are nested inside any AWS infrastructure container
/// (`AwsCloud`, `AwsAccount`, `Region`, `Vpc`, `Subnet`, etc.).
pub(super) fn check_external_nodes_outside_aws_boundary(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        if !is_external_or_actor_node(node) {
            continue;
        }
        let Some(aws_ancestor) = enclosing_aws_infra_container(ctx, node.parent.as_deref()) else {
            continue;
        };
        report.push(ValidationIssue::warning(
            validator_codes::BP_EXTERNAL_NODE_INSIDE_AWS_BOUNDARY,
            format!("{page_path}.topology.nodes[{idx}].parent"),
            format!(
                "external/actor node '{}' ('{}') is nested inside AWS container '{}' ('{}'); external actors and systems must sit outside aws_cloud (root left for caller/input, or an external_zone outside aws_cloud for external repos/reviewers)",
                node.id,
                node.label,
                aws_ancestor.id,
                aws_ancestor.kind.as_str()
            ),
        ));
    }
}
