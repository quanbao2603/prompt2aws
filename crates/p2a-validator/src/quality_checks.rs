use std::collections::{BTreeMap, HashSet};

use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::{
    is_aws_catalog_id, AwsScope, Container, ContainerKind, EdgeDirection, Node, NodeKind,
    ValidationIssue, ValidationReport, MAX_AI_PAGE_DESCRIPTION_BYTES,
};

use crate::codes::{quality_targets, validator_codes};
use crate::context::PageContext;

/// Runs shared (provider-neutral) diagram-quality diagnostic warnings without mutating `ctx.page`.
pub(crate) fn validate_shared_quality_checks(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    check_empty_containers(ctx, page_path, report);
    check_label_targets(ctx, page_path, report);
    check_duplicate_actor_labels(ctx, page_path, report);
    check_description_preservation_limit(ctx, page_path, report);
    check_mixed_external_containers(ctx, page_path, report);
}

/// Runs AWS-profile orphan-node & ambiguous-boundary diagnostics for curated `Regional` services.
///
/// Never warns `Global`, `External`, `unknown`, `fallback`, `general-icons`, or `actor` /
/// `external_system` nodes as misplaced at root.
pub(crate) fn validate_orphan_aws_nodes(
    ctx: &PageContext<'_>,
    page_path: &str,
    registry: &CatalogRegistry,
    report: &mut ValidationReport,
) {
    let regions: Vec<&Container> = ctx
        .page
        .topology
        .containers
        .iter()
        .filter(|c| c.kind == ContainerKind::Region)
        .collect();
    let top_boundaries: Vec<&Container> = ctx
        .page
        .topology
        .containers
        .iter()
        .filter(|c| matches!(c.kind, ContainerKind::AwsAccount | ContainerKind::AwsCloud))
        .collect();

    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        if matches!(node.kind, NodeKind::Actor | NodeKind::ExternalSystem) {
            continue;
        }
        let Some(cref) = &node.catalog_ref else {
            continue;
        };
        if !is_aws_catalog_id(&cref.catalog_id) {
            continue;
        }
        if cref.category.as_deref() == Some("general-icons")
            || cref.entry_id.contains(":general-icons:")
        {
            continue;
        }
        if registry.get(&cref.entry_id).is_none() {
            continue;
        }
        let ResolvedRule::Curated(rule) = registry.rule_for(&cref.entry_id) else {
            continue;
        };
        if rule.scope != AwsScope::Regional {
            continue;
        }
        if ctx.effective_parent_kind(node.parent.as_deref()) != "root" {
            continue;
        }

        let path = format!("{page_path}.topology.nodes[{idx}].parent");
        let node_region = trimmed_region(node.aws_ref.as_ref().and_then(|r| r.region.as_deref()));

        if !regions.is_empty() {
            diagnose_root_regional_with_regions(
                node,
                &cref.entry_id,
                node_region,
                &regions,
                path,
                report,
            );
        } else if !top_boundaries.is_empty() {
            if top_boundaries.len() == 1 {
                let target = top_boundaries[0];
                report.push(ValidationIssue::warning(
                    validator_codes::BP_ORPHAN_AWS_NODE,
                    path,
                    format!(
                        "regional AWS node '{}' ('{}') sits at root; consider placing it inside a region or '{}' ({})",
                        node.id,
                        cref.entry_id,
                        target.id,
                        target.kind.as_str()
                    ),
                ));
            } else {
                report.push(ValidationIssue::warning(
                    validator_codes::AMBIGUOUS_BOUNDARY,
                    path,
                    format!(
                        "regional AWS node '{}' ('{}') sits at root with {} candidate AWS account/cloud boundaries; leaving placement unchanged",
                        node.id,
                        cref.entry_id,
                        top_boundaries.len()
                    ),
                ));
            }
        } else {
            report.push(ValidationIssue::warning(
                validator_codes::BP_ORPHAN_AWS_NODE,
                path,
                format!(
                    "regional AWS node '{}' ('{}') sits at root without a region boundary",
                    node.id, cref.entry_id
                ),
            ));
        }
    }
}

fn diagnose_root_regional_with_regions(
    node: &Node,
    entry_id: &str,
    node_region: Option<&str>,
    regions: &[&Container],
    path: String,
    report: &mut ValidationReport,
) {
    if regions.len() == 1 {
        let reg = regions[0];
        let reg_region = trimmed_region(reg.aws_ref.as_ref().and_then(|r| r.region.as_deref()));
        if let (Some(nr), Some(rr)) = (node_region, reg_region) {
            if !nr.eq_ignore_ascii_case(rr) {
                report.push(ValidationIssue::warning(
                    validator_codes::AMBIGUOUS_BOUNDARY,
                    path,
                    format!(
                        "regional AWS node '{}' specifies region '{}' while region container '{}' specifies '{}'; leaving placement unchanged",
                        node.id, nr, reg.id, rr
                    ),
                ));
                return;
            }
        }
        report.push(ValidationIssue::warning(
            validator_codes::BP_ORPHAN_AWS_NODE,
            path,
            format!(
                "regional AWS node '{}' ('{}') sits at root while region boundary '{}' is available",
                node.id, entry_id, reg.id
            ),
        ));
        return;
    }

    if let Some(nr) = node_region {
        let matches: Vec<&Container> = regions
            .iter()
            .copied()
            .filter(|reg| {
                trimmed_region(reg.aws_ref.as_ref().and_then(|r| r.region.as_deref()))
                    .is_some_and(|rr| rr.eq_ignore_ascii_case(nr))
            })
            .collect();
        if matches.len() == 1 {
            report.push(ValidationIssue::warning(
                validator_codes::BP_ORPHAN_AWS_NODE,
                path,
                format!(
                    "regional AWS node '{}' ('{}', region='{}') sits at root while matching region boundary '{}' is available",
                    node.id, entry_id, nr, matches[0].id
                ),
            ));
            return;
        }
    }

    report.push(ValidationIssue::warning(
        validator_codes::AMBIGUOUS_BOUNDARY,
        path,
        format!(
            "regional AWS node '{}' ('{}') sits at root with {} candidate region boundaries; leaving placement unchanged",
            node.id,
            entry_id,
            regions.len()
        ),
    ));
}

fn trimmed_region(region: Option<&str>) -> Option<&str> {
    region.map(str::trim).filter(|r| !r.is_empty())
}

fn check_empty_containers(ctx: &PageContext<'_>, page_path: &str, report: &mut ValidationReport) {
    let mut non_empty_ids: HashSet<&str> = HashSet::new();

    for c in &ctx.page.topology.containers {
        if let Some(pid) = c.parent.as_deref() {
            non_empty_ids.insert(pid);
        }
    }
    for n in &ctx.page.topology.nodes {
        if let Some(pid) = n.parent.as_deref() {
            non_empty_ids.insert(pid);
        }
        if let Some(sim) = &n.simulation {
            for ep in &sim.endpoints {
                if let Some(target_id) = ep.target_node_id.as_deref() {
                    non_empty_ids.insert(target_id);
                }
            }
        }
    }
    for ann in &ctx.page.topology.annotations {
        if let Some(pid) = ann.parent.as_deref() {
            non_empty_ids.insert(pid);
        }
        if let Some(target_id) = ann.attach_to.as_deref() {
            non_empty_ids.insert(target_id);
        }
    }
    for edge in &ctx.page.topology.edges {
        non_empty_ids.insert(edge.from.as_str());
        non_empty_ids.insert(edge.to.as_str());
    }

    for (idx, container) in ctx.page.topology.containers.iter().enumerate() {
        if !non_empty_ids.contains(container.id.as_str()) {
            report.push(ValidationIssue::warning(
                validator_codes::BP_EMPTY_CONTAINER,
                format!("{page_path}.topology.containers[{idx}]"),
                format!(
                    "container '{}' ('{}') has no descendants, annotations, or references",
                    container.id, container.label
                ),
            ));
        }
    }
}

fn check_label_targets(ctx: &PageContext<'_>, page_path: &str, report: &mut ValidationReport) {
    for (idx, container) in ctx.page.topology.containers.iter().enumerate() {
        let len = container.label.chars().count();
        if len > quality_targets::CONTAINER_LABEL_MAX_CHARS {
            report.push(ValidationIssue::warning(
                validator_codes::BP_VERBOSE_CONTAINER_LABEL,
                format!("{page_path}.topology.containers[{idx}].label"),
                format!(
                    "container '{}' label has {} Unicode scalars (target <= {})",
                    container.id,
                    len,
                    quality_targets::CONTAINER_LABEL_MAX_CHARS
                ),
            ));
        }
        if let Some(sub) = &container.subtitle {
            let sub_len = sub.chars().count();
            if sub_len > quality_targets::SUBTITLE_MAX_CHARS {
                report.push(ValidationIssue::warning(
                    validator_codes::BP_VERBOSE_SUBTITLE,
                    format!("{page_path}.topology.containers[{idx}].subtitle"),
                    format!(
                        "container '{}' subtitle has {} Unicode scalars (target <= {})",
                        container.id,
                        sub_len,
                        quality_targets::SUBTITLE_MAX_CHARS
                    ),
                ));
            }
        }
    }

    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        let len = node.label.chars().count();
        if len > quality_targets::NODE_LABEL_MAX_CHARS {
            report.push(ValidationIssue::warning(
                validator_codes::BP_VERBOSE_NODE_LABEL,
                format!("{page_path}.topology.nodes[{idx}].label"),
                format!(
                    "node '{}' label has {} Unicode scalars (target <= {})",
                    node.id,
                    len,
                    quality_targets::NODE_LABEL_MAX_CHARS
                ),
            ));
        }
        if let Some(sub) = &node.subtitle {
            let sub_len = sub.chars().count();
            if sub_len > quality_targets::SUBTITLE_MAX_CHARS {
                report.push(ValidationIssue::warning(
                    validator_codes::BP_VERBOSE_SUBTITLE,
                    format!("{page_path}.topology.nodes[{idx}].subtitle"),
                    format!(
                        "node '{}' subtitle has {} Unicode scalars (target <= {})",
                        node.id,
                        sub_len,
                        quality_targets::SUBTITLE_MAX_CHARS
                    ),
                ));
            }
        }
    }

    for (idx, edge) in ctx.page.topology.edges.iter().enumerate() {
        if let Some(label) = &edge.label {
            let len = label.chars().count();
            if len > quality_targets::EDGE_LABEL_MAX_CHARS {
                report.push(ValidationIssue::warning(
                    validator_codes::BP_VERBOSE_EDGE_LABEL,
                    format!("{page_path}.topology.edges[{idx}].label"),
                    format!(
                        "edge '{}' label has {} Unicode scalars (target <= {}); consider shortening label and preserving detail in edge.description",
                        edge.id,
                        len,
                        quality_targets::EDGE_LABEL_MAX_CHARS
                    ),
                ));
            }
        }
    }
}

fn is_actor_node(node: &Node) -> bool {
    node.kind == NodeKind::Actor
        || node
            .catalog_ref
            .as_ref()
            .is_some_and(|c| c.entry_id == "resource:general-icons:users" || c.slug == "users")
}

fn check_duplicate_actor_labels(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    let mut groups: BTreeMap<(String, String), Vec<(usize, &str)>> = BTreeMap::new();
    for (idx, node) in ctx.page.topology.nodes.iter().enumerate() {
        if !is_actor_node(node) {
            continue;
        }
        let norm_label = node.label.trim().to_lowercase();
        if norm_label.is_empty() {
            continue;
        }
        let norm_subtitle = node.subtitle.as_deref().unwrap_or("").trim().to_lowercase();
        groups
            .entry((norm_label, norm_subtitle))
            .or_default()
            .push((idx, node.id.as_str()));
    }

    let mut flagged: Vec<(usize, &str, Vec<&str>)> = Vec::new();
    for entries in groups.values() {
        if entries.len() < 2 {
            continue;
        }
        for &(idx, id) in entries {
            let peers: Vec<&str> = entries
                .iter()
                .filter(|&&(other_idx, _)| other_idx != idx)
                .map(|&(_, other_id)| other_id)
                .collect();
            flagged.push((idx, id, peers));
        }
    }
    flagged.sort_by_key(|(idx, _, _)| *idx);

    for (idx, id, peers) in flagged {
        let label = ctx.page.topology.nodes[idx].label.trim();
        report.push(ValidationIssue::warning(
            validator_codes::BP_DUPLICATE_ACTOR_LABEL,
            format!("{page_path}.topology.nodes[{idx}].label"),
            format!(
                "actor node '{}' shares generic/duplicate label '{}' with [{}]; clarify distinct role or subtitle without merging IDs",
                id,
                label,
                peers.join(", ")
            ),
        ));
    }
}

fn check_description_preservation_limit(
    ctx: &PageContext<'_>,
    page_path: &str,
    report: &mut ValidationReport,
) {
    let total_bytes: usize = ctx
        .page
        .topology
        .edges
        .iter()
        .filter_map(|e| e.description.as_deref())
        .map(str::len)
        .sum();
    if total_bytes > MAX_AI_PAGE_DESCRIPTION_BYTES {
        report.push(ValidationIssue::warning(
            validator_codes::DESCRIPTION_PRESERVATION_LIMIT,
            format!("{page_path}.topology.edges"),
            format!(
                "page total edge description bytes ({total_bytes}) exceeds AI preservation budget ({MAX_AI_PAGE_DESCRIPTION_BYTES} bytes)"
            ),
        ));
    }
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

fn is_aws_node(ctx: &PageContext<'_>, node: &Node) -> bool {
    if matches!(node.kind, NodeKind::Actor | NodeKind::ExternalSystem) {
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

fn check_mixed_external_containers(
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
