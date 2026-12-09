use std::collections::HashSet;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{AwsScope, Container, ContainerKind, ValidationIssue, ValidationReport};

use crate::codes::validator_codes;
use crate::context::PageContext;

use super::curated_aws_rule_for_node;
use super::external_containers::is_external_or_actor_node;

fn find_ancestor_of_kind<'a>(
    ctx: &PageContext<'a>,
    start_parent: Option<&str>,
    target_kind: ContainerKind,
) -> Option<&'a Container> {
    let mut visited = HashSet::new();
    let mut current = start_parent;
    while let Some(cid) = current {
        if !visited.insert(cid) {
            break;
        }
        let container = ctx.containers.get(cid)?;
        if container.kind == target_kind {
            return Some(container);
        }
        current = container.parent.as_deref();
    }
    None
}

fn find_container_outside_region<'a>(
    ctx: &PageContext<'a>,
    target_kind: ContainerKind,
) -> Option<&'a Container> {
    ctx.page.topology.containers.iter().find(|c| {
        c.kind == target_kind
            && ctx
                .enclosing_region_container(c.parent.as_deref())
                .is_none()
    })
}

/// Warns when a `Global`-scoped AWS service (e.g., IAM, Route 53, CloudFront) is placed inside a
/// `Region` (or `Vpc`/`Subnet` inside a `Region`) while an `AwsAccount` or `AwsCloud` container
/// exists above or outside the region.
pub(crate) fn check_global_services_inside_region(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    report: &mut ValidationReport,
) {
    let fallback_account = find_container_outside_region(ctx, ContainerKind::AwsAccount);
    let fallback_cloud = find_container_outside_region(ctx, ContainerKind::AwsCloud);

    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        if is_external_or_actor_node(node) {
            continue;
        }
        let Some((entry_id, rule)) = curated_aws_rule_for_node(node, registry) else {
            continue;
        };
        if rule.scope != AwsScope::Global {
            continue;
        }
        let Some(region) = ctx.enclosing_region_container(node.parent.as_deref()) else {
            continue;
        };

        let account_target =
            find_ancestor_of_kind(ctx, region.parent.as_deref(), ContainerKind::AwsAccount)
                .or(fallback_account);
        let cloud_target =
            find_ancestor_of_kind(ctx, region.parent.as_deref(), ContainerKind::AwsCloud)
                .or(fallback_cloud);

        let lift_hint = if let Some(acct) = account_target {
            format!(
                "lift it into aws_account '{}' ('{}') outside region",
                acct.id, acct.label
            )
        } else if let Some(cloud) = cloud_target {
            format!(
                "lift it into an aws_account (or aws_cloud '{}') outside region",
                cloud.id
            )
        } else {
            continue;
        };

        report.push(ValidationIssue::warning(
            validator_codes::BP_GLOBAL_SERVICE_INSIDE_REGION,
            format!("{page_path}.topology.nodes[{idx}].parent"),
            format!(
                "Global AWS service '{}' ('{}', entry='{}') is nested inside region '{}' ('{}'); {lift_hint}",
                node.id, node.label, entry_id, region.id, region.label
            ),
        ));
    }
}
