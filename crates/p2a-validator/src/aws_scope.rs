use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::{AwsScope, ContainerKind, ValidationIssue, ValidationReport};

use crate::codes::validator_codes;
use crate::context::PageContext;
use crate::ValidatorOptions;

/// Layer 3: validates AWS container nesting hierarchy and node scope placement.
pub fn validate_aws_scope(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    options: ValidatorOptions,
    report: &mut ValidationReport,
) {
    if !ctx.aws_profile_active {
        return;
    }

    validate_container_hierarchy(ctx, page_path, report);
    validate_node_placement(ctx, page_path, registry, options, report);
}

fn validate_container_hierarchy(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    for (idx, container) in ctx.page.topology.containers.iter().enumerate() {
        // Transparent grouping containers may live anywhere.
        if matches!(
            container.kind,
            ContainerKind::ComponentGroup | ContainerKind::Custom(_)
        ) {
            continue;
        }

        let nearest = ctx.nearest_typed_ancestor(container.parent.as_deref());
        let parent_kind = nearest.map(|c| &c.kind);

        let is_valid = match container.kind {
            ContainerKind::AwsCloud | ContainerKind::OnPremises | ContainerKind::ExternalZone => {
                parent_kind.is_none()
            }
            ContainerKind::AwsAccount => {
                matches!(parent_kind, None | Some(ContainerKind::AwsCloud))
            }
            ContainerKind::Region => matches!(
                parent_kind,
                None | Some(ContainerKind::AwsCloud | ContainerKind::AwsAccount)
            ),
            ContainerKind::Vpc => matches!(
                parent_kind,
                None | Some(
                    ContainerKind::AwsCloud | ContainerKind::AwsAccount | ContainerKind::Region
                )
            ),
            ContainerKind::AvailabilityZone => {
                matches!(
                    parent_kind,
                    Some(ContainerKind::Region | ContainerKind::Vpc)
                )
            }
            ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet => matches!(
                parent_kind,
                Some(ContainerKind::Vpc | ContainerKind::AvailabilityZone)
            ),
            ContainerKind::SecurityGroup | ContainerKind::AutoScalingGroup => matches!(
                parent_kind,
                Some(
                    ContainerKind::Vpc
                        | ContainerKind::AvailabilityZone
                        | ContainerKind::PublicSubnet
                        | ContainerKind::PrivateSubnet
                )
            ),
            ContainerKind::ComponentGroup | ContainerKind::Custom(_) => true,
        };

        if !is_valid {
            let parent_desc = parent_kind.map_or("root", ContainerKind::as_str);
            report.push(ValidationIssue::error(
                validator_codes::INVALID_CONTAINER_HIERARCHY,
                format!("{page_path}.topology.containers[{idx}].parent"),
                format!(
                    "container '{}' (kind '{}') cannot be nested under '{}'",
                    container.id,
                    container.kind.as_str(),
                    parent_desc
                ),
            ));
        }
    }
}

fn validate_node_placement(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    options: ValidatorOptions,
    report: &mut ValidationReport,
) {
    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        let Some(cref) = &node.catalog_ref else {
            continue;
        };
        if cref.catalog_id != "aws-icons" {
            continue;
        }
        let Some(ResolvedRule::Curated(rule)) = registry.rule_for(&cref.entry_id) else {
            continue;
        };

        let nearest = ctx.nearest_typed_ancestor(node.parent.as_deref());
        let parent_kind = nearest.map_or("root", |c| c.kind.as_str());
        let path = format!("{page_path}.topology.nodes[{idx}].parent");

        // Precedence 1: Explicit hard forbidden placement -> blocking Error.
        if rule.forbidden_parent_kinds.iter().any(|k| k == parent_kind) {
            report.push(ValidationIssue::error(
                validator_codes::INVALID_AWS_SCOPE,
                path,
                format!(
                    "node '{}' ('{}', scope '{:?}') cannot be placed inside '{}'",
                    node.id, cref.entry_id, rule.scope, parent_kind
                ),
            ));
            continue;
        }

        // Precedence 2: Contextual placement (e.g., ECR inside private_subnet via VPC Endpoint) -> Warning.
        if rule
            .contextual_parent_kinds
            .iter()
            .any(|k| k == parent_kind)
        {
            report.push(ValidationIssue::warning(
                validator_codes::CONTEXTUAL_VPC_PLACEMENT,
                path,
                format!(
                    "node '{}' ('{}') is placed inside '{}'; ensure VPC Endpoint or private connectivity is modeled",
                    node.id, cref.entry_id, parent_kind
                ),
            ));
            continue;
        }

        // Precedence 3: Allowed parent kinds check.
        if !rule.allowed_parent_kinds.is_empty()
            && !rule.allowed_parent_kinds.iter().any(|k| k == parent_kind)
        {
            let outside_vpc =
                matches!(parent_kind, "root" | "aws_cloud" | "aws_account" | "region");
            if matches!(rule.scope, AwsScope::Vpc | AwsScope::Subnet) && outside_vpc {
                let msg = format!(
                    "VPC/Subnet-scoped node '{}' ('{}') is placed outside a VPC (in '{}')",
                    node.id, cref.entry_id, parent_kind
                );
                if options.strict_aws {
                    report.push(ValidationIssue::error(
                        validator_codes::MISSING_VPC_BOUNDARY,
                        path,
                        msg,
                    ));
                } else {
                    report.push(ValidationIssue::warning(
                        validator_codes::MISSING_VPC_BOUNDARY,
                        path,
                        msg,
                    ));
                }
            } else {
                report.push(ValidationIssue::error(
                    validator_codes::INVALID_AWS_SCOPE,
                    path,
                    format!(
                        "node '{}' ('{}', scope '{:?}') is not allowed inside '{}'",
                        node.id, cref.entry_id, rule.scope, parent_kind
                    ),
                ));
            }
        }
    }
}
