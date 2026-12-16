//! Offline AWS cost estimation and before/after cost delta computation (`CORE-P1-4`).

use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{
    canonicalize_document, fingerprint_topology, ArchitectureDocument, ArchitecturePage, Node,
};

use super::rates::{
    baseline_unit_price_usd, compute_price_table_hash, lookup_sku_unit_price_usd,
    region_multiplier_for,
};
use super::{
    round2, CostDeltaReport, NodeCostLine, PricingEstimateOptions, PricingReport,
    OFFLINE_PRICE_SNAPSHOT_DATE, OFFLINE_PRICE_TTL_DAYS, PRICING_ENGINE_VERSION,
};
use crate::ApplicationError;

pub fn compute_cost_delta(
    before_doc: &ArchitectureDocument,
    proposed_doc: &ArchitectureDocument,
    region_override: Option<&str>,
) -> Result<CostDeltaReport, ApplicationError> {
    compute_cost_delta_with_options(
        before_doc,
        proposed_doc,
        &PricingEstimateOptions {
            region: region_override.map(str::to_string),
            ..Default::default()
        },
    )
}

pub fn compute_cost_delta_with_options(
    before_doc: &ArchitectureDocument,
    proposed_doc: &ArchitectureDocument,
    options: &PricingEstimateOptions,
) -> Result<CostDeltaReport, ApplicationError> {
    let before = estimate_offline_for_page(before_doc, options)?;
    let proposed = estimate_offline_for_page(proposed_doc, options)?;
    let delta =
        ((proposed.total_monthly_usd_est - before.total_monthly_usd_est) * 100.0).round() / 100.0;
    let pct = if before.total_monthly_usd_est > 0.0 {
        ((delta / before.total_monthly_usd_est) * 1000.0).round() / 10.0
    } else {
        0.0
    };
    let before_map: BTreeMap<&str, &NodeCostLine> = before
        .line_items
        .iter()
        .map(|l| (l.node_id.as_str(), l))
        .collect();
    let mut assumptions_changed = Vec::new();
    for line in &proposed.line_items {
        match before_map.get(line.node_id.as_str()) {
            None => assumptions_changed.push(format!(
                "+ {} ({}) +${:.2}/mo",
                line.node_id, line.service_key, line.monthly_usd_est
            )),
            Some(prev) if (prev.monthly_usd_est - line.monthly_usd_est).abs() > 0.01 => {
                assumptions_changed.push(format!(
                    "~ {} ({}): ${:.2} -> ${:.2}/mo",
                    line.node_id, line.service_key, prev.monthly_usd_est, line.monthly_usd_est
                ))
            }
            _ => {}
        }
    }
    let proposed_map: BTreeMap<&str, &NodeCostLine> = proposed
        .line_items
        .iter()
        .map(|l| (l.node_id.as_str(), l))
        .collect();
    for line in &before.line_items {
        if !proposed_map.contains_key(line.node_id.as_str()) {
            assumptions_changed.push(format!(
                "- {} ({}) -${:.2}/mo",
                line.node_id, line.service_key, line.monthly_usd_est
            ));
        }
    }
    Ok(CostDeltaReport {
        before_estimate: before,
        proposed_estimate: proposed,
        delta_monthly_usd: delta,
        percentage_delta: pct,
        assumptions_changed,
    })
}

pub fn estimate_architecture_cost_offline(
    doc: &ArchitectureDocument,
    region_override: Option<&str>,
) -> Result<PricingReport, ApplicationError> {
    estimate_offline_for_page(
        doc,
        &PricingEstimateOptions {
            region: region_override.map(str::to_string),
            ..Default::default()
        },
    )
}

/// Page-aware (`Some(page_id)`) or whole-document all-page (`None`) offline AWS cost estimator.
pub fn estimate_offline_for_page(
    doc: &ArchitectureDocument,
    options: &PricingEstimateOptions,
) -> Result<PricingReport, ApplicationError> {
    for (node_id, ov) in &options.what_if_overrides {
        if let Some(q) = ov.quantity {
            if !q.is_finite() || !(0.0..=1_000_000.0).contains(&q) {
                return Err(ApplicationError::InvalidInput {
                    code: "PRICING_INVALID_QUANTITY",
                    message: format!("invalid pricing quantity '{q}' for node '{node_id}': must be finite within 0..=1000000"),
                });
            }
        }
    }
    let canonical = canonicalize_document(doc);
    let topo_fp = fingerprint_topology(&canonical)?;
    let requested_page = options
        .page_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let target_pages: Vec<&ArchitecturePage> = match requested_page {
        Some(pid) => vec![canonical
            .pages
            .iter()
            .find(|p| p.id == pid)
            .ok_or_else(|| ApplicationError::PageNotFound {
                page_id: pid.to_string(),
            })?],
        None => canonical.pages.iter().collect(),
    };

    let region = options
        .region
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(canonical
            .profiles
            .pricing
            .as_ref()
            .and_then(|p| p.default_region.as_deref()))
        .or(canonical.meta.default_region.as_deref())
        .unwrap_or("us-east-1")
        .to_string();
    let currency = canonical
        .profiles
        .pricing
        .as_ref()
        .and_then(|p| p.currency.clone())
        .unwrap_or_else(|| "USD".to_string());
    let region_mult = region_multiplier_for(region.as_str());

    let mut line_items = Vec::new();
    let mut totals_by_container: BTreeMap<String, f64> = BTreeMap::new();
    let mut unpriced_node_ids = Vec::new();
    let mut unknown_sku_node_ids = Vec::new();
    let mut seen_shared_resources: BTreeSet<String> = BTreeSet::new();
    let mut total_min = 0.0f64;
    let mut total_est = 0.0f64;
    let mut total_max = 0.0f64;

    for page in target_pages {
        let parent_by_container = container_parent_map(page);
        for node in &page.topology.nodes {
            if !seen_shared_resources.insert(shared_resource_dedup_key(node)) {
                continue;
            }
            let what_if = options.what_if_overrides.get(&node.id);
            let raw_qty = what_if
                .and_then(|o| o.quantity)
                .or_else(|| node.pricing.as_ref().and_then(|p| p.quantity));
            let qty = resolve_node_quantity(raw_qty, &node.id)?;
            let explicit_sku = what_if
                .and_then(|o| o.sku.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    node.pricing
                        .as_ref()
                        .and_then(|p| p.sku.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                });
            let service_slug = node
                .catalog_ref
                .as_ref()
                .map(|c| c.slug.as_str())
                .unwrap_or(node.id.as_str());
            let quote = if let Some(sku) = explicit_sku {
                if let Some(found) = lookup_sku_unit_price_usd(sku) {
                    Some((sku.to_string(), found))
                } else {
                    unknown_sku_node_ids.push(node.id.clone());
                    continue;
                }
            } else {
                baseline_unit_price_usd(service_slug).map(|found| (service_slug.to_string(), found))
            };
            if let Some((service_key, (min_u, est_u, max_u, assumption))) = quote {
                let (min_v, est_v, max_v) = (
                    round2(min_u * qty * region_mult),
                    round2(est_u * qty * region_mult),
                    round2(max_u * qty * region_mult),
                );
                total_min += min_v;
                total_est += est_v;
                total_max += max_v;
                rollup_container_ancestors(
                    node.parent.as_deref(),
                    &parent_by_container,
                    est_v,
                    &mut totals_by_container,
                );
                line_items.push(NodeCostLine {
                    node_id: node.id.clone(),
                    label: node.label.clone(),
                    service_key,
                    monthly_usd_min: min_v,
                    monthly_usd_est: est_v,
                    monthly_usd_max: max_v,
                    assumption: assumption.to_string(),
                });
            } else {
                unpriced_node_ids.push(node.id.clone());
            }
        }
    }

    Ok(PricingReport {
        engine_version: PRICING_ENGINE_VERSION.to_string(),
        price_source: format!("offline_snapshot:{OFFLINE_PRICE_SNAPSHOT_DATE}"),
        effective_date: OFFLINE_PRICE_SNAPSHOT_DATE.to_string(),
        ttl_days: OFFLINE_PRICE_TTL_DAYS,
        price_table_hash: compute_price_table_hash(),
        confidence: "Estimated (offline baseline)".to_string(),
        currency,
        region,
        document_id: canonical.meta.id,
        document_revision: canonical.document_revision,
        topology_fingerprint: topo_fp,
        line_items,
        totals_by_container,
        total_monthly_usd_min: round2(total_min),
        total_monthly_usd_est: round2(total_est),
        total_monthly_usd_max: round2(total_max),
        unpriced_node_ids,
        unknown_sku_node_ids,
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
