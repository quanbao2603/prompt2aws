use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::{AwsScope, ContainerKind, ValidationIssue, ValidationReport};

use crate::codes::validator_codes;
use crate::context::PageContext;

/// Layer 3A + 3B: Validates AWS container hierarchy and AWS node placement scope.
pub fn validate_aws_scope(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    strict_aws: bool,
    report: &mut ValidationReport,
) {
    validate_container_hierarchy(ctx, page_path, report);
    validate_node_placement(ctx, page_path, registry, strict_aws, report);
}

fn validate_container_hierarchy(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    for (idx, container) in ctx.page.topology.containers.iter().enumerate() {
        let path = format!("{page_path}.topology.containers[{idx}].parent");
        let effective_parent = ctx.effective_parent_kind(container.parent.as_deref());

        let allowed: Option<&[&str]> = match &container.kind {
            ContainerKind::AwsCloud => Some(&["root"]),
            ContainerKind::AwsAccount => Some(&["root", "aws_cloud"]),
            ContainerKind::Region => Some(&["root", "aws_cloud", "aws_account"]),
            ContainerKind::Vpc => Some(&["root", "aws_cloud", "aws_account", "region"]),
            ContainerKind::AvailabilityZone => Some(&["region", "vpc"]),
            ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet => {
                Some(&["vpc", "availability_zone"])
            }
            ContainerKind::SecurityGroup | ContainerKind::AutoScalingGroup => Some(&[
                "vpc",
                "availability_zone",
                "public_subnet",
                "private_subnet",
            ]),
            ContainerKind::OnPremises | ContainerKind::ExternalZone => Some(&["root"]),
            // Component groups and custom containers inherit scope transparently.
            ContainerKind::ComponentGroup | ContainerKind::Custom(_) => None,
        };

        if let Some(valid_parents) = allowed {
            if !valid_parents.contains(&effective_parent) {
                report.push(ValidationIssue::error(
                    validator_codes::INVALID_CONTAINER_HIERARCHY,
                    path,
                    format!(
                        "container '{}' (kind='{}') cannot be placed inside '{}'; allowed parents: [{}]",
                        container.id,
                        container.kind.as_str(),
                        effective_parent,
                        valid_parents.join(", ")
                    ),
                ));
            }
        }
    }
}

fn validate_node_placement(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    strict_aws: bool,
    report: &mut ValidationReport,
) {
    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        let Some(cref) = &node.catalog_ref else {
            continue;
        };
        if cref.catalog_id != "aws-icons" {
            continue;
        }
        // Skip unknown catalog entries; Layer 2 already emitted UNKNOWN_CATALOG_ENTRY.
        if registry.get(&cref.entry_id).is_none() {
            continue;
        }

        let ResolvedRule::Curated(rule) = registry.rule_for(&cref.entry_id) else {
            // Uncurated fallback entries already got UNKNOWN_CURATED_RULE warning in Layer 2.
            continue;
        };

        let effective_parent = ctx.effective_parent_kind(node.parent.as_deref());
        let path = format!("{page_path}.topology.nodes[{idx}].parent");

        // Precedence 1: Hard forbidden placement -> blocking Error.
        if rule
            .forbidden_parent_kinds
            .iter()
            .any(|k| k == effective_parent)
        {
            report.push(ValidationIssue::error(
                validator_codes::INVALID_AWS_SCOPE,
                path,
                format!(
                    "node '{}' ('{}', scope={:?}) is forbidden inside '{}'",
                    node.id, cref.entry_id, rule.scope, effective_parent
                ),
            ));
            continue;
        }

        // Precedence 2: Contextual placement (e.g. Regional ECR inside Private Subnet via VPC Endpoint) -> Warning.
        if rule
            .contextual_parent_kinds
            .iter()
            .any(|k| k == effective_parent)
        {
            report.push(ValidationIssue::warning(
                validator_codes::CONTEXTUAL_VPC_PLACEMENT,
                path,
                format!(
                    "node '{}' ('{}', scope={:?}) is placed inside '{}'; verify VPC Endpoint / private connectivity",
                    node.id, cref.entry_id, rule.scope, effective_parent
                ),
            ));
            continue;
        }

        // Precedence 3: Directly allowed placement -> OK.
        if rule.allowed_parent_kinds.is_empty()
            || rule
                .allowed_parent_kinds
                .iter()
                .any(|k| k == effective_parent)
        {
            continue;
        }

        // Precedence 4: VPC/Subnet-scoped service placed outside a VPC boundary.
        let is_vpc_scoped = matches!(rule.scope, AwsScope::Vpc | AwsScope::Az | AwsScope::Subnet);
        let is_outside_vpc = matches!(
            effective_parent,
            "root" | "aws_cloud" | "aws_account" | "region"
        );
        if is_vpc_scoped && is_outside_vpc {
            let msg = format!(
                "VPC/subnet-scoped node '{}' ('{}') should be placed inside a VPC or subnet rather than '{}'",
                node.id, cref.entry_id, effective_parent
            );
            if strict_aws {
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
            continue;
        }

        // Precedence 5: Remaining disallowed placement -> blocking Error.
        report.push(ValidationIssue::error(
            validator_codes::INVALID_AWS_SCOPE,
            path,
            format!(
                "node '{}' ('{}', scope={:?}) is not allowed inside '{}'; allowed: [{}]",
                node.id,
                cref.entry_id,
                rule.scope,
                effective_parent,
                rule.allowed_parent_kinds.join(", ")
            ),
        ));
    }
}
