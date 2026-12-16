//! Rule 2: Evidence-backed AWS boundary creation on truly empty pages during text generation.

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_schema::model::{ArchitectureDocument, ArchitecturePage, Container, ContainerKind};
use p2a_schema::patch::TopologyOperation;
use p2a_schema::TopologyPatch;
use p2a_security_core::Redactor;

use super::helpers::{
    alloc_unique_id, collect_used_ids, extract_aws_region_codes, has_adoptable_regional_node,
};
use super::types::{HygieneContext, HygieneRule, NormalizationReport, SourceBoundaryEvidence};

/// Extracts evidence-backed AWS boundary context from specification text and explicit document alias.
///
/// Deliberately ignores `base_doc.meta.default_region` because starter/scratch documents default it
/// to `"us-east-1"` even when the user specification mentions no AWS region.
pub fn extract_source_boundary_evidence(
    prompt: &str,
    base_doc: &ArchitectureDocument,
) -> Option<SourceBoundaryEvidence> {
    let regions = extract_aws_region_codes(prompt);
    let lower = prompt.to_ascii_lowercase();

    let multi_region = contains_any_phrase(
        &lower,
        &[
            "multi-region",
            "multi region",
            "multiple regions",
            "cross-region",
            "cross region",
            "across regions",
        ],
    );
    let multi_account = contains_any_phrase(
        &lower,
        &[
            "multi-account",
            "multi account",
            "multiple accounts",
            "cross-account",
            "cross account",
            "across accounts",
        ],
    );
    let generic_region = contains_any_phrase(
        &lower,
        &[
            "aws region",
            "single region",
            "single-region",
            "same region",
            "primary region",
            "one region",
        ],
    );
    let generic_account = contains_any_phrase(
        &lower,
        &[
            "aws account",
            "single aws account",
            "single account",
            "same account",
            "same aws account",
            "primary account",
        ],
    );
    let cloud_phrase = lower.contains("aws cloud");

    let account_ids = extract_account_ids(prompt);
    let alias = base_doc
        .meta
        .aws_account_alias
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Redactor::new().redact_text(s).0);

    let ambiguous = multi_region || multi_account || regions.len() > 1 || account_ids.len() > 1;
    let region = if !ambiguous && regions.len() == 1 {
        regions.into_iter().next()
    } else {
        None
    };
    let account_id = if !ambiguous && account_ids.len() == 1 {
        account_ids.into_iter().next()
    } else {
        None
    };
    let has_region_evidence = !ambiguous && (region.is_some() || generic_region);
    let has_account_evidence =
        !ambiguous && (account_id.is_some() || alias.is_some() || generic_account);
    let has_cloud_evidence = cloud_phrase || has_region_evidence || has_account_evidence;

    if !ambiguous && !has_cloud_evidence && !has_account_evidence && !has_region_evidence {
        return None;
    }

    Some(SourceBoundaryEvidence {
        has_cloud_evidence,
        has_account_evidence,
        account_id,
        account_label: alias,
        has_region_evidence,
        region,
        ambiguous,
    })
}

pub(super) struct BoundaryEvidenceEnv<'a> {
    pub(super) base_page: &'a ArchitecturePage,
    pub(super) catalog: &'a CatalogRegistry,
    pub(super) ctx: &'a HygieneContext,
    pub(super) redactor: &'a Redactor,
}

pub(super) fn create_evidence_backed_boundaries(
    env: &BoundaryEvidenceEnv<'_>,
    patch: &mut TopologyPatch,
    report: &mut NormalizationReport,
    containers: &mut BTreeMap<String, Container>,
    hygiene_created: &mut BTreeSet<String>,
) {
    let BoundaryEvidenceEnv {
        base_page,
        catalog,
        ctx,
        redactor,
    } = *env;
    let base_is_empty = base_page.topology.containers.is_empty()
        && base_page.topology.nodes.is_empty()
        && base_page.topology.edges.is_empty()
        && base_page.topology.annotations.is_empty();
    if !base_is_empty {
        return;
    }

    let Some(ev) = ctx.source_evidence.as_ref() else {
        if has_adoptable_regional_node(patch, catalog, "region", None) {
            report.push_diagnostic(
                redactor,
                "HYGIENE_NO_BOUNDARY_EVIDENCE",
                HygieneRule::BoundaryCreation,
                None,
                "Skipped boundary creation: no source account/region evidence present",
            );
        }
        return;
    };

    if ev.ambiguous {
        report.push_diagnostic(
            redactor,
            "HYGIENE_AMBIGUOUS_SOURCE_BOUNDARY",
            HygieneRule::BoundaryCreation,
            None,
            "Skipped boundary creation: ambiguous multi-region or multi-account evidence",
        );
        return;
    }
    if !ev.supports_region() && !ev.supports_account() {
        return;
    }

    let target_kind = if ev.supports_region() {
        "region"
    } else {
        "aws_account"
    };
    if !has_adoptable_regional_node(patch, catalog, target_kind, ev.region.as_deref()) {
        return;
    }

    let has_region_or_vpc = containers.values().any(|c| {
        matches!(
            c.kind,
            ContainerKind::Region
                | ContainerKind::Vpc
                | ContainerKind::AvailabilityZone
                | ContainerKind::PublicSubnet
                | ContainerKind::PrivateSubnet
        )
    });
    if has_region_or_vpc {
        return;
    }

    let cloud_ids: Vec<String> = containers
        .values()
        .filter(|c| c.kind == ContainerKind::AwsCloud)
        .map(|c| c.id.clone())
        .collect();
    let account_ids: Vec<String> = containers
        .values()
        .filter(|c| c.kind == ContainerKind::AwsAccount)
        .map(|c| c.id.clone())
        .collect();
    if cloud_ids.len() > 1 || account_ids.len() > 1 {
        report.push_diagnostic(
            redactor,
            "HYGIENE_AMBIGUOUS_BOUNDARY",
            HygieneRule::BoundaryCreation,
            None,
            "Skipped boundary creation: multiple aws_cloud or aws_account containers exist",
        );
        return;
    }

    let mut used_ids = collect_used_ids(base_page, patch);
    let mut created: Vec<Container> = Vec::new();

    let cloud_id = if let Some(existing_cloud) = cloud_ids.first() {
        Some(existing_cloud.clone())
    } else if account_ids.is_empty() {
        let cid = alloc_unique_id("aws_cloud", &mut used_ids);
        created.push(make_container(
            cid.clone(),
            ContainerKind::AwsCloud,
            "AWS Cloud",
            None,
            None,
        ));
        Some(cid)
    } else {
        None
    };

    let account_id = if let Some(existing_acct) = account_ids.first() {
        Some(existing_acct.clone())
    } else if ev.supports_account() {
        let aid = alloc_unique_id("aws_account", &mut used_ids);
        let subtitle = ev.account_id.clone().or_else(|| ev.account_label.clone());
        created.push(make_container(
            aid.clone(),
            ContainerKind::AwsAccount,
            "AWS Account",
            subtitle,
            cloud_id.clone(),
        ));
        Some(aid)
    } else {
        None
    };

    if ev.supports_region() {
        let rid = alloc_unique_id("aws_region", &mut used_ids);
        created.push(make_container(
            rid,
            ContainerKind::Region,
            "AWS Region",
            ev.region.clone(),
            account_id.or(cloud_id),
        ));
    }

    if created.is_empty() {
        return;
    }

    let mut new_ops = Vec::with_capacity(created.len() + patch.operations.len());
    for c in &created {
        hygiene_created.insert(c.id.clone());
        containers.insert(c.id.clone(), c.clone());
        report.push_change(
            redactor,
            HygieneRule::BoundaryCreation,
            &c.id,
            "Evidence-backed AWS boundary missing on empty page",
            &format!("Created {} container '{}'", c.kind.as_str(), c.id),
        );
        new_ops.push(TopologyOperation::AddContainer {
            container: c.clone(),
        });
    }
    new_ops.append(&mut patch.operations);
    patch.operations = new_ops;
}

fn make_container(
    id: String,
    kind: ContainerKind,
    label: &str,
    subtitle: Option<String>,
    parent: Option<String>,
) -> Container {
    Container {
        id,
        kind,
        label: label.to_string(),
        subtitle,
        parent,
        icon_ref: None,
        border_style: None,
        metadata: BTreeMap::new(),
        iac: None,
        aws_ref: None,
    }
}

fn contains_any_phrase(lower: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| lower.contains(p))
}

fn extract_account_ids(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    if !text.to_ascii_lowercase().contains("account") {
        return found;
    }
    for tok in text.split(|c: char| !c.is_ascii_digit()) {
        if tok.len() == 12 && tok.bytes().all(|b| b.is_ascii_digit()) {
            found.insert(tok.to_string());
        }
    }
    found
}
