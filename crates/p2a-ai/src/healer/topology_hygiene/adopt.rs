//! Rules 1 & 3: Conservative Safe Adopt and Empty Container Preservation/Hygiene-Only Pruning.

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::model::{ArchitecturePage, AwsScope, Container, ContainerKind, NodeKind};
use p2a_schema::patch::TopologyOperation;
use p2a_schema::{is_aws_catalog_id, TopologyPatch};
use p2a_security_core::Redactor;

use super::helpers::{
    collect_effective_containers, collect_explicitly_reparented_nodes, has_region_ref_conflict,
    is_container_strictly_empty, rule_allows_parent,
};
use super::types::{HygieneContext, HygieneRule, NormalizationReport};

pub(super) fn apply_boundary_rules(
    base_page: &ArchitecturePage,
    patch: &mut TopologyPatch,
    catalog: &CatalogRegistry,
    ctx: &HygieneContext,
    redactor: &Redactor,
    report: &mut NormalizationReport,
) {
    let mut hygiene_created = BTreeSet::new();
    let mut containers = collect_effective_containers(base_page, patch);

    if ctx.mode.allows_boundary_creation() {
        let env = super::evidence::BoundaryEvidenceEnv {
            base_page,
            catalog,
            ctx,
            redactor,
        };
        super::evidence::create_evidence_backed_boundaries(
            &env,
            patch,
            report,
            &mut containers,
            &mut hygiene_created,
        );
    }

    adopt_unparented_regional_nodes(patch, catalog, ctx, redactor, report, &containers);
    enforce_empty_container_policy(
        base_page,
        patch,
        redactor,
        report,
        &mut containers,
        &hygiene_created,
    );
}

fn adopt_unparented_regional_nodes(
    patch: &mut TopologyPatch,
    catalog: &CatalogRegistry,
    ctx: &HygieneContext,
    redactor: &Redactor,
    report: &mut NormalizationReport,
    containers: &BTreeMap<String, Container>,
) {
    let explicitly_reparented = collect_explicitly_reparented_nodes(patch);
    let boundary_choice = resolve_unambiguous_regional_boundary(containers);

    for op in &mut patch.operations {
        let TopologyOperation::AddNode { node } = op else {
            continue;
        };
        if node.parent.is_some() || explicitly_reparented.contains(&node.id) {
            continue;
        }
        if matches!(node.kind, NodeKind::Actor | NodeKind::ExternalSystem) {
            continue;
        }
        let Some(cref) = node.catalog_ref.as_ref() else {
            continue;
        };
        if !is_aws_catalog_id(&cref.catalog_id) || catalog.get(&cref.entry_id).is_none() {
            continue;
        }

        let rule = match catalog.rule_for(&cref.entry_id) {
            ResolvedRule::Curated(r) => r,
            ResolvedRule::Fallback(_) => {
                report.push_diagnostic(
                    redactor,
                    "HYGIENE_FALLBACK_RULE_SKIPPED",
                    HygieneRule::SafeAdopt,
                    Some(&node.id),
                    &format!(
                        "Left node '{}' untouched: entry '{}' uses fallback catalog rule",
                        node.id, cref.entry_id
                    ),
                );
                continue;
            }
        };

        if rule.scope != AwsScope::Regional {
            if matches!(rule.scope, AwsScope::Vpc | AwsScope::Az | AwsScope::Subnet) {
                report.push_diagnostic(
                    redactor,
                    "HYGIENE_VPC_SCOPE_UNADOPTED",
                    HygieneRule::SafeAdopt,
                    Some(&node.id),
                    &format!(
                        "Left VPC/subnet-scoped node '{}' untouched at root (never fabricating VPC)",
                        node.id
                    ),
                );
            }
            continue;
        }

        if !ctx.mode.allows_hierarchy_adopt() {
            report.push_diagnostic(
                redactor,
                "HYGIENE_VISION_PASS2_NO_REPARENT",
                HygieneRule::SafeAdopt,
                Some(&node.id),
                &format!(
                    "Diagnostic only in {:?}: Regional node '{}' sits at root",
                    ctx.mode, node.id
                ),
            );
            continue;
        }

        let target = match &boundary_choice {
            BoundaryChoice::Unique(c) => c,
            BoundaryChoice::Ambiguous(msg) => {
                report.push_diagnostic(
                    redactor,
                    "HYGIENE_AMBIGUOUS_BOUNDARY",
                    HygieneRule::SafeAdopt,
                    Some(&node.id),
                    &format!("Left Regional node '{}' untouched: {msg}", node.id),
                );
                continue;
            }
            BoundaryChoice::None => continue,
        };

        let target_kind = target.kind.as_str();
        if !rule_allows_parent(rule, target_kind) {
            report.push_diagnostic(
                redactor,
                "HYGIENE_BOUNDARY_DISALLOWED_BY_RULE",
                HygieneRule::SafeAdopt,
                Some(&node.id),
                &format!(
                    "Left node '{}' untouched: curated rule forbids '{}'",
                    node.id, target_kind
                ),
            );
            continue;
        }

        if has_region_ref_conflict(node, target) {
            report.push_diagnostic(
                redactor,
                "HYGIENE_AMBIGUOUS_BOUNDARY",
                HygieneRule::SafeAdopt,
                Some(&node.id),
                &format!(
                    "Left node '{}' untouched: aws_ref.region conflicts with '{}'",
                    node.id, target.id
                ),
            );
            continue;
        }

        node.parent = Some(target.id.clone());
        report.push_change(
            redactor,
            HygieneRule::SafeAdopt,
            &node.id,
            &format!(
                "Curated Regional node adopted into single unambiguous {target_kind} boundary"
            ),
            &format!("Set parent of '{}' to '{}'", node.id, target.id),
        );
    }
}

fn enforce_empty_container_policy(
    base_page: &ArchitecturePage,
    patch: &mut TopologyPatch,
    redactor: &Redactor,
    report: &mut NormalizationReport,
    containers: &mut BTreeMap<String, Container>,
    hygiene_created: &BTreeSet<String>,
) {
    let mut changed = true;
    while changed {
        changed = false;
        let to_prune: Vec<String> = hygiene_created
            .iter()
            .filter(|cid| containers.contains_key(cid.as_str()))
            .filter(|cid| is_container_strictly_empty(cid, base_page, patch, containers))
            .cloned()
            .collect();
        for cid in to_prune {
            if let Some(c) = containers.get(&cid) {
                if !c.metadata.is_empty()
                    || c.subtitle.is_some()
                    || c.iac.is_some()
                    || c.aws_ref.is_some()
                    || c.icon_ref.is_some()
                    || c.border_style.is_some()
                {
                    continue;
                }
            }
            containers.remove(&cid);
            patch.operations.retain(
                |op| !matches!(op, TopologyOperation::AddContainer { container } if container.id == cid),
            );
            report.push_change(
                redactor,
                HygieneRule::EmptyContainerPrune,
                &cid,
                "Hygiene-created container had no children or references",
                &format!("Pruned empty hygiene-created container '{cid}'"),
            );
            changed = true;
        }
    }

    let ids: Vec<String> = containers.keys().cloned().collect();
    for cid in ids {
        if is_container_strictly_empty(&cid, base_page, patch, containers) {
            report.push_diagnostic(
                redactor,
                "HYGIENE_EMPTY_CONTAINER_PRESERVED",
                HygieneRule::EmptyContainerPrune,
                Some(&cid),
                &format!("Preserved empty container '{cid}' (user/LLM-authored)"),
            );
        }
    }
}

enum BoundaryChoice<'a> {
    Unique(&'a Container),
    Ambiguous(&'static str),
    None,
}

fn resolve_unambiguous_regional_boundary(
    containers: &BTreeMap<String, Container>,
) -> BoundaryChoice<'_> {
    let regions: Vec<&Container> = containers
        .values()
        .filter(|c| c.kind == ContainerKind::Region)
        .collect();
    let accounts: Vec<&Container> = containers
        .values()
        .filter(|c| c.kind == ContainerKind::AwsAccount)
        .collect();

    if regions.len() > 1 || accounts.len() > 1 {
        return BoundaryChoice::Ambiguous("multiple region or aws_account boundaries present");
    }
    if regions.len() == 1 && accounts.len() == 1 {
        let reg = regions[0];
        let acct = accounts[0];
        if is_descendant_of(reg, &acct.id, containers) {
            return BoundaryChoice::Unique(reg);
        }
        return BoundaryChoice::Ambiguous("region and aws_account are disjoint sibling boundaries");
    }
    if let Some(reg) = regions.first() {
        return BoundaryChoice::Unique(reg);
    }
    if let Some(acct) = accounts.first() {
        return BoundaryChoice::Unique(acct);
    }
    BoundaryChoice::None
}

fn is_descendant_of(
    start: &Container,
    ancestor_id: &str,
    containers: &BTreeMap<String, Container>,
) -> bool {
    let mut visited = BTreeSet::new();
    let mut cursor = start.parent.as_deref();
    while let Some(cid) = cursor {
        if cid == ancestor_id {
            return true;
        }
        if !visited.insert(cid) {
            break;
        }
        cursor = containers.get(cid).and_then(|c| c.parent.as_deref());
    }
    false
}
