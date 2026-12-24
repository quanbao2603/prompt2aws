use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::{
    is_aws_catalog_id, AwsScope, Container, ContainerKind, ValidationIssue, ValidationReport,
};

use crate::codes::validator_codes;
use crate::context::PageContext;

/// Typed error returned when no valid AWS parent container can be resolved for a container kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerParentResolutionError {
    pub code: &'static str,
    pub container_kind: String,
    pub allowed_parents: Vec<&'static str>,
    pub message: String,
}

impl ContainerParentResolutionError {
    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn is_retryable(&self) -> bool {
        false
    }
}

impl fmt::Display for ContainerParentResolutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ContainerParentResolutionError {}

/// Authoritative allowed semantic parent kinds for a given [`ContainerKind`].
///
/// Returns `None` for transparent containers (`component_group`, `custom`) which may live at any
/// nesting level and inherit AWS scope from their nearest semantic ancestor.
pub fn allowed_parent_kinds_for(kind: &ContainerKind) -> Option<&'static [&'static str]> {
    match kind {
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
    }
}

/// Authoritative AWS container hierarchy map (`container_kind -> allowed_effective_parent_kinds`).
///
/// Single source of truth shared between `validate_container_hierarchy`, application use cases,
/// and `GET /api/v1/catalog/metadata`. Transparent kinds (`component_group`, `custom`) are absent
/// because they accept any parent.
pub fn container_allowed_parent_kinds() -> BTreeMap<&'static str, Vec<&'static str>> {
    const CONSTRAINED: &[ContainerKind] = &[
        ContainerKind::AwsCloud,
        ContainerKind::AwsAccount,
        ContainerKind::Region,
        ContainerKind::Vpc,
        ContainerKind::AvailabilityZone,
        ContainerKind::PublicSubnet,
        ContainerKind::PrivateSubnet,
        ContainerKind::SecurityGroup,
        ContainerKind::AutoScalingGroup,
        ContainerKind::OnPremises,
        ContainerKind::ExternalZone,
    ];
    let mut map = BTreeMap::new();
    for kind in CONSTRAINED {
        if let Some(parents) = allowed_parent_kinds_for(kind) {
            map.insert(kind.as_str(), parents.to_vec());
        }
    }
    map
}

/// Resolves a valid parent container ID for adding a container of `kind` onto a page.
///
/// 1. Transparent kinds (`component_group`, `custom`) attach to `selected_parent_id` if present
///    in `containers`, otherwise root (`None`).
/// 2. Constrained AWS kinds prefer `selected_parent_id` when its effective semantic kind is
///    allowed (transparent ancestors are walked cleanly).
/// 3. Otherwise prefers the most-specific existing container whose kind is in the allowed list
///    (e.g., `region` before `aws_cloud` for a new `vpc`, `availability_zone` before `vpc` for a
///    new subnet).
/// 4. Falls back to root (`None`) if `"root"` is allowed; otherwise returns a typed error.
pub fn resolve_valid_container_parent(
    kind: &ContainerKind,
    containers: &[Container],
    selected_parent_id: Option<&str>,
) -> Result<Option<String>, ContainerParentResolutionError> {
    let by_id: HashMap<&str, &Container> = containers.iter().map(|c| (c.id.as_str(), c)).collect();

    let Some(valid_parents) = allowed_parent_kinds_for(kind) else {
        let valid_selected = selected_parent_id
            .filter(|sid| by_id.contains_key(*sid))
            .map(str::to_string);
        return Ok(valid_selected);
    };

    if let Some(sid) = selected_parent_id {
        if by_id.contains_key(sid) {
            let eff = effective_kind_for_slice(Some(sid), &by_id);
            if valid_parents.contains(&eff) {
                return Ok(Some(sid.to_string()));
            }
        }
    }

    for &preferred_kind in valid_parents.iter().rev() {
        if preferred_kind == "root" {
            continue;
        }
        if let Some(hit) = containers
            .iter()
            .find(|c| c.kind.as_str() == preferred_kind)
        {
            return Ok(Some(hit.id.clone()));
        }
    }

    if valid_parents.contains(&"root") {
        return Ok(None);
    }

    Err(ContainerParentResolutionError {
        code: validator_codes::INVALID_CONTAINER_HIERARCHY,
        container_kind: kind.as_str().to_string(),
        allowed_parents: valid_parents.to_vec(),
        message: format!(
            "container '{}' requires an existing parent of kind: [{}]",
            kind.as_str(),
            valid_parents.join(", ")
        ),
    })
}

fn effective_kind_for_slice(
    parent_id: Option<&str>,
    by_id: &HashMap<&str, &Container>,
) -> &'static str {
    let mut visited = HashSet::new();
    let mut current = parent_id;
    while let Some(cid) = current {
        if !visited.insert(cid) {
            break;
        }
        let Some(container) = by_id.get(cid) else {
            break;
        };
        match &container.kind {
            ContainerKind::ComponentGroup | ContainerKind::Custom(_) => {
                current = container.parent.as_deref();
            }
            ContainerKind::AwsCloud => return "aws_cloud",
            ContainerKind::AwsAccount => return "aws_account",
            ContainerKind::Region => return "region",
            ContainerKind::Vpc => return "vpc",
            ContainerKind::AvailabilityZone => return "availability_zone",
            ContainerKind::PublicSubnet => return "public_subnet",
            ContainerKind::PrivateSubnet => return "private_subnet",
            ContainerKind::SecurityGroup => return "security_group",
            ContainerKind::AutoScalingGroup => return "auto_scaling_group",
            ContainerKind::OnPremises => return "on_premises",
            ContainerKind::ExternalZone => return "external_zone",
        }
    }
    "root"
}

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
    validate_region_ref_consistency(ctx, page_path, report);
}

fn validate_region_ref_consistency(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    for (idx, container) in ctx.page.topology.containers.iter().enumerate() {
        let Some(c_region) = container
            .aws_ref
            .as_ref()
            .and_then(|r| r.region.as_deref())
            .map(str::trim)
            .filter(|r| !r.is_empty())
        else {
            continue;
        };
        if let Some(enclosing) = ctx.enclosing_region_container(container.parent.as_deref()) {
            if let Some(enc_region) = enclosing
                .aws_ref
                .as_ref()
                .and_then(|r| r.region.as_deref())
                .map(str::trim)
                .filter(|r| !r.is_empty())
            {
                if !c_region.eq_ignore_ascii_case(enc_region) {
                    report.push(ValidationIssue::warning(
                        validator_codes::AMBIGUOUS_BOUNDARY,
                        format!("{page_path}.topology.containers[{idx}].aws_ref.region"),
                        format!(
                            "container '{}' specifies region '{}' inside region container '{}' ('{}'); leaving boundary unchanged",
                            container.id, c_region, enclosing.id, enc_region
                        ),
                    ));
                }
            }
        }
    }

    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        let Some(n_region) = node
            .aws_ref
            .as_ref()
            .and_then(|r| r.region.as_deref())
            .map(str::trim)
            .filter(|r| !r.is_empty())
        else {
            continue;
        };
        if let Some(enclosing) = ctx.enclosing_region_container(node.parent.as_deref()) {
            if let Some(enc_region) = enclosing
                .aws_ref
                .as_ref()
                .and_then(|r| r.region.as_deref())
                .map(str::trim)
                .filter(|r| !r.is_empty())
            {
                if !n_region.eq_ignore_ascii_case(enc_region) {
                    report.push(ValidationIssue::warning(
                        validator_codes::AMBIGUOUS_BOUNDARY,
                        format!("{page_path}.topology.nodes[{idx}].aws_ref.region"),
                        format!(
                            "node '{}' specifies region '{}' inside region container '{}' ('{}'); leaving placement unchanged",
                            node.id, n_region, enclosing.id, enc_region
                        ),
                    ));
                }
            }
        }
    }
}

fn validate_container_hierarchy(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    for (idx, container) in ctx.page.topology.containers.iter().enumerate() {
        let path = format!("{page_path}.topology.containers[{idx}].parent");
        let effective_parent = ctx.effective_parent_kind(container.parent.as_deref());

        let allowed = allowed_parent_kinds_for(&container.kind);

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
        if !is_aws_catalog_id(&cref.catalog_id) || registry.get(&cref.entry_id).is_none() {
            continue;
        }
        let ResolvedRule::Curated(rule) = registry.rule_for(&cref.entry_id) else {
            continue;
        };
        let effective_parent = ctx.effective_parent_kind(node.parent.as_deref());
        let path = format!("{page_path}.topology.nodes[{idx}].parent");
        validate_single_node_placement(
            &node.id,
            &cref.entry_id,
            rule,
            effective_parent,
            path,
            strict_aws,
            report,
        );
    }
}

fn validate_single_node_placement(
    node_id: &str,
    entry_id: &str,
    rule: &p2a_schema::catalog::CuratedServiceRule,
    effective_parent: &str,
    path: String,
    strict_aws: bool,
    report: &mut ValidationReport,
) {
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
                "node '{node_id}' ('{entry_id}', scope={:?}) is forbidden inside '{effective_parent}'",
                rule.scope
            ),
        ));
        return;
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
                "node '{node_id}' ('{entry_id}', scope={:?}) is placed inside '{effective_parent}'; verify VPC Endpoint / private connectivity",
                rule.scope
            ),
        ));
        return;
    }

    // Precedence 3: Directly allowed placement -> OK.
    if rule.allowed_parent_kinds.is_empty()
        || rule
            .allowed_parent_kinds
            .iter()
            .any(|k| k == effective_parent)
    {
        return;
    }

    // Precedence 4: VPC/Subnet-scoped service placed outside a VPC boundary.
    let is_vpc_scoped = matches!(rule.scope, AwsScope::Vpc | AwsScope::Az | AwsScope::Subnet);
    let is_outside_vpc = matches!(
        effective_parent,
        "root" | "aws_cloud" | "aws_account" | "region"
    );
    if is_vpc_scoped && is_outside_vpc {
        let msg = format!(
            "VPC/subnet-scoped node '{node_id}' ('{entry_id}') should be placed inside a VPC or subnet rather than '{effective_parent}'"
        );
        let issue = if strict_aws {
            ValidationIssue::error(validator_codes::MISSING_VPC_BOUNDARY, path, msg)
        } else {
            ValidationIssue::warning(validator_codes::MISSING_VPC_BOUNDARY, path, msg)
        };
        report.push(issue);
        return;
    }

    // Precedence 5: Remaining disallowed placement -> blocking Error.
    report.push(ValidationIssue::error(
        validator_codes::INVALID_AWS_SCOPE,
        path,
        format!(
            "node '{node_id}' ('{entry_id}', scope={:?}) is not allowed inside '{effective_parent}'; allowed: [{}]",
            rule.scope,
            rule.allowed_parent_kinds.join(", ")
        ),
    ));
}
