//! Shared page selection, validation, and shared-resource deduplication for offline/online pricing.

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{ArchitectureDocument, ArchitecturePage, Node};

use super::round2;
use super::PricingEstimateOptions;
use crate::ApplicationError;

pub(super) fn select_target_pages<'a>(
    canonical: &'a ArchitectureDocument,
    options: &PricingEstimateOptions,
) -> Result<Vec<&'a ArchitecturePage>, ApplicationError> {
    let requested_page = options
        .page_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match requested_page {
        Some(pid) => Ok(vec![canonical
            .pages
            .iter()
            .find(|p| p.id == pid)
            .ok_or_else(|| ApplicationError::PageNotFound {
                page_id: pid.to_string(),
            })?]),
        None => Ok(canonical.pages.iter().collect()),
    }
}

pub(super) fn validate_what_if_quantities(
    options: &PricingEstimateOptions,
) -> Result<(), ApplicationError> {
    if let Some((node_id, q)) = options.what_if_overrides.iter().find_map(|(id, o)| {
        o.quantity
            .filter(|q| !q.is_finite() || !(0.0..=1_000_000.0).contains(q))
            .map(|q| (id, q))
    }) {
        return Err(ApplicationError::InvalidInput {
            code: "PRICING_INVALID_QUANTITY",
            message: format!(
                "invalid pricing quantity '{q}' for node '{node_id}': must be finite within 0..=1000000"
            ),
        });
    }
    Ok(())
}

pub(super) fn resolve_region<'a>(
    canonical: &'a ArchitectureDocument,
    region_override: Option<&'a str>,
) -> &'a str {
    region_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(canonical
            .profiles
            .pricing
            .as_ref()
            .and_then(|p| p.default_region.as_deref()))
        .or(canonical.meta.default_region.as_deref())
        .unwrap_or("us-east-1")
}

pub(super) fn resolve_explicit_sku<'a>(
    node: &'a Node,
    what_if: Option<&'a super::PricingWhatIfNodeOverride>,
) -> Option<&'a str> {
    what_if
        .and_then(|o| o.sku.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            node.pricing
                .as_ref()
                .and_then(|p| p.sku.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
}

pub(super) fn container_parent_map(page: &ArchitecturePage) -> BTreeMap<&str, Option<&str>> {
    page.topology
        .containers
        .iter()
        .map(|c| (c.id.as_str(), c.parent.as_deref()))
        .collect()
}

pub(super) fn resolve_node_quantity(
    raw_qty: Option<f64>,
    node_id: &str,
) -> Result<f64, ApplicationError> {
    match raw_qty {
        Some(q) if !q.is_finite() || !(0.0..=1_000_000.0).contains(&q) => {
            Err(ApplicationError::InvalidInput {
                code: "PRICING_INVALID_QUANTITY",
                message: format!(
                    "invalid pricing quantity '{q}' for node '{node_id}': must be finite within 0..=1000000"
                ),
            })
        }
        Some(q) => Ok(q),
        None => Ok(1.0),
    }
}

pub(super) fn shared_resource_dedup_key(node: &Node) -> String {
    if let Some(ref r) = node.aws_ref {
        if let Some(arn) = r.arn.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return format!("arn:{arn}");
        }
        if let Some(rid) = r
            .resource_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return format!("rid:{rid}");
        }
    }
    format!("node:{}", node.id)
}

pub(super) fn rollup_container_ancestors(
    direct_parent: Option<&str>,
    parent_by_container: &BTreeMap<&str, Option<&str>>,
    est_v: f64,
    totals: &mut BTreeMap<String, f64>,
) {
    let mut visited: BTreeSet<&str> = BTreeSet::new();
    let mut cur = direct_parent;
    while let Some(cid) = cur {
        if !visited.insert(cid) {
            break;
        }
        let entry = totals.entry(cid.to_string()).or_insert(0.0);
        *entry = round2(*entry + est_v);
        cur = parent_by_container.get(cid).copied().flatten();
    }
}
