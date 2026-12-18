//! Offline AWS cost estimation and before/after cost delta computation (`CORE-P1-4`, Wave P1).

use std::collections::{BTreeMap, BTreeSet};

use p2a_ports::{BulkPricingSnapshotData, BulkSkuRate, PriceUnit};
use p2a_schema::{
    canonicalize_document, fingerprint_topology, ArchitectureDocument, ArchitecturePage, Node,
};

use super::rates::{
    baseline_service_entry, compute_price_table_hash, embedded_snapshot_date,
    lookup_sku_unit_price_usd, region_multiplier_for, BillingModel,
};
use super::workload::{
    compute_metadata_adjusted_cost, MetadataCostInput, NodeUsageProfile, PriceBasis, WorkloadPreset,
};
use super::{
    round2, CostDeltaReport, NodeCostLine, PricingEstimateOptions, PricingReport,
    OFFLINE_PRICE_TTL_DAYS, PRICING_ENGINE_VERSION,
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
    estimate_offline_for_page_with_snapshot(doc, options, None)
}

/// Offline cost estimator using an optional verified AWS Public Bulk Price List snapshot.
struct OfflineAccum {
    line_items: Vec<NodeCostLine>,
    totals_by_container: BTreeMap<String, f64>,
    total_min: f64,
    total_est: f64,
    total_max: f64,
}

impl OfflineAccum {
    fn new() -> Self {
        Self {
            line_items: Vec::new(),
            totals_by_container: BTreeMap::new(),
            total_min: 0.0,
            total_est: 0.0,
            total_max: 0.0,
        }
    }

    fn push_node(
        &mut self,
        node: &Node,
        parent_by_container: &BTreeMap<&str, Option<&str>>,
        line: NodeCostLine,
    ) {
        self.total_min += line.monthly_usd_min;
        self.total_est += line.monthly_usd_est;
        self.total_max += line.monthly_usd_max;
        rollup_container_ancestors(
            node.parent.as_deref(),
            parent_by_container,
            line.monthly_usd_est,
            &mut self.totals_by_container,
        );
        self.line_items.push(line);
    }
}

pub fn estimate_offline_for_page_with_snapshot(
    doc: &ArchitectureDocument,
    options: &PricingEstimateOptions,
    bulk_snapshot: Option<&BulkPricingSnapshotData>,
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
    let preset = options.workload_preset;

    let mut accum = OfflineAccum::new();
    let mut unpriced_node_ids = Vec::new();
    let mut unknown_sku_node_ids = Vec::new();
    let mut seen_shared_resources: BTreeSet<String> = BTreeSet::new();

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
            let usage = NodeUsageProfile::from_node(node);

            if let Some(sku) = explicit_sku {
                if let Some((min_u, est_u, max_u, assumption)) = lookup_sku_unit_price_usd(sku) {
                    let leaf = service_slug.to_ascii_lowercase();
                    let is_db_like = leaf.contains("rds")
                        || leaf.contains("aurora")
                        || leaf.contains("elasticache")
                        || leaf.contains("neptune")
                        || leaf.contains("documentdb");
                    let multi_az_factor = if is_db_like && usage.multi_az {
                        2.0
                    } else {
                        1.0
                    };
                    let mult = region_mult * qty * preset.default_scale_factor() * multi_az_factor;
                    let (min_v, est_v, max_v) = (
                        round2(min_u * mult),
                        round2(est_u * mult),
                        round2(max_u * mult),
                    );
                    let az_note = if (multi_az_factor - 1.0).abs() > 1e-6 {
                        " x Multi-AZ standby (2x)"
                    } else {
                        ""
                    };
                    accum.push_node(
                        node,
                        &parent_by_container,
                        NodeCostLine {
                            node_id: node.id.clone(),
                            label: node.label.clone(),
                            service_key: sku.to_string(),
                            sku: Some(sku.to_string()),
                            quantity: Some(qty),
                            unit_monthly_usd: Some(round2(est_u * region_mult * multi_az_factor)),
                            monthly_usd_min: min_v,
                            monthly_usd_est: est_v,
                            monthly_usd_max: max_v,
                            assumption: if az_note.is_empty() {
                                assumption.to_string()
                            } else {
                                format!("{assumption}{az_note}")
                            },
                            price_basis: if est_u == 0.0 && max_u == 0.0 {
                                PriceBasis::FreeTierZero
                            } else {
                                PriceBasis::EmbeddedOfficialSnapshot
                            },
                            billing_unit: "Unit".to_string(),
                            formula_breakdown: format!(
                                "{sku} ({region}) ${est_u:.2}/mo x qty {qty:.2} x region {region_mult:.2}x{az_note}"
                            ),
                        },
                    );
                } else {
                    unknown_sku_node_ids.push(node.id.clone());
                }
                continue;
            }

            let Some(entry) = baseline_service_entry(service_slug) else {
                unpriced_node_ids.push(node.id.clone());
                continue;
            };

            // Prefer verified AWS Public Bulk snapshot rate for this (region, ServiceCode) when present.
            if entry.billing_model != BillingModel::Free {
                if let Some(snap) = bulk_snapshot {
                    if let Some(rate) = snap
                        .region_rates
                        .get(region.as_str())
                        .and_then(|svcs| svcs.get(entry.aws_service_code.as_str()))
                    {
                        if let Some(computed) = compute_bulk_snapshot_rate(
                            rate,
                            entry.id.as_str(),
                            region.as_str(),
                            qty,
                            region_mult,
                            preset,
                            &usage,
                        ) {
                            let service_key = entry.id.clone();
                            accum.push_node(
                                node,
                                &parent_by_container,
                                NodeCostLine {
                                    node_id: node.id.clone(),
                                    label: node.label.clone(),
                                    service_key: service_key.clone(),
                                    sku: rate
                                        .sku_code
                                        .clone()
                                        .or_else(|| Some(entry.default_sku.clone())),
                                    quantity: Some(qty),
                                    unit_monthly_usd: Some(round2(if qty.abs() > 1e-9 {
                                        computed.1 / qty
                                    } else {
                                        computed.1
                                    })),
                                    monthly_usd_min: computed.0,
                                    monthly_usd_est: computed.1,
                                    monthly_usd_max: computed.2,
                                    assumption: rate.description.clone(),
                                    price_basis: PriceBasis::AwsBulkSnapshot,
                                    billing_unit: rate.unit.as_str().to_string(),
                                    formula_breakdown: format!(
                                        "{} ({region}) AWS bulk snapshot ${:.4}/{} x qty {qty:.2}",
                                        entry.id,
                                        rate.unit_price_usd,
                                        rate.unit.as_str()
                                    ),
                                },
                            );
                            continue;
                        }
                    }
                }
            }

            let computed = compute_metadata_adjusted_cost(MetadataCostInput {
                service_slug: &entry.id,
                service_key: &entry.id,
                region: region.as_str(),
                base_min: entry.min_usd,
                base_est: entry.est_usd,
                base_max: entry.max_usd,
                billing_model: entry.billing_model,
                billing_unit: entry.billing_unit.as_deref(),
                region_overrides: &entry.region_overrides,
                qty,
                region_mult,
                preset,
                usage: &usage,
            });
            let service_key = entry.id.clone();
            let price_basis = if computed.is_free {
                PriceBasis::FreeTierZero
            } else {
                PriceBasis::EmbeddedOfficialSnapshot
            };
            let unit_monthly_usd = if computed.is_free {
                Some(0.0)
            } else {
                Some(round2(
                    computed.est_usd / if qty.abs() > 1e-9 { qty } else { 1.0 },
                ))
            };
            accum.push_node(
                node,
                &parent_by_container,
                NodeCostLine {
                    node_id: node.id.clone(),
                    label: node.label.clone(),
                    service_key: service_key.clone(),
                    sku: Some(entry.default_sku.clone()),
                    quantity: Some(qty),
                    unit_monthly_usd,
                    monthly_usd_min: computed.min_usd,
                    monthly_usd_est: computed.est_usd,
                    monthly_usd_max: computed.max_usd,
                    assumption: if computed.is_free {
                        entry.assumption.clone()
                    } else {
                        computed.formula_breakdown.clone()
                    },
                    price_basis,
                    billing_unit: computed.billing_unit,
                    formula_breakdown: computed.formula_breakdown,
                },
            );
        }
    }

    let snapshot_date = bulk_snapshot
        .map(|s| s.publication_date.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| embedded_snapshot_date());
    let price_source = if bulk_snapshot.is_some() {
        format!("offline_bulk_snapshot:{snapshot_date}")
    } else {
        format!("offline_snapshot:{snapshot_date}")
    };

    Ok(PricingReport {
        engine_version: PRICING_ENGINE_VERSION.to_string(),
        price_source,
        effective_date: snapshot_date.to_string(),
        ttl_days: OFFLINE_PRICE_TTL_DAYS,
        price_table_hash: compute_price_table_hash(),
        confidence: "Estimated (offline baseline)".to_string(),
        currency,
        region,
        document_id: canonical.meta.id,
        document_revision: canonical.document_revision,
        topology_fingerprint: topo_fp,
        line_items: accum.line_items,
        totals_by_container: accum.totals_by_container,
        total_monthly_usd_min: round2(accum.total_min),
        total_monthly_usd_est: round2(accum.total_est),
        total_monthly_usd_max: round2(accum.total_max),
        unpriced_node_ids,
        unknown_sku_node_ids,
    })
}

fn compute_bulk_snapshot_rate(
    rate: &BulkSkuRate,
    service_slug: &str,
    region: &str,
    qty: f64,
    region_mult: f64,
    preset: WorkloadPreset,
    usage: &NodeUsageProfile,
) -> Option<(f64, f64, f64, f64)> {
    let is_db_like = service_slug.contains("rds")
        || service_slug.contains("aurora")
        || service_slug.contains("elasticache");
    let az_factor = if is_db_like && usage.multi_az {
        2.0
    } else {
        1.0
    };
    let preset_factor = preset.default_scale_factor();
    let unit = rate.unit_price_usd;
    if !unit.is_finite() || unit < 0.0 {
        return None;
    }
    let est = match rate.unit {
        PriceUnit::PerHour => unit * 730.0 * qty * preset_factor * az_factor,
        PriceUnit::PerGbMonth => {
            let gb = usage.storage_gb.unwrap_or(50.0).max(0.0);
            unit * gb * qty * preset_factor * az_factor
        }
        PriceUnit::PerMillionRequests => {
            let reqs = usage.requests_per_month.unwrap_or(1_000_000.0).max(0.0);
            unit * (reqs / 1_000_000.0) * qty * preset_factor
        }
        PriceUnit::Per1kTokens => {
            let tokens_k = usage.monthly_input_tokens_1k.unwrap_or(0.0).max(0.0)
                + usage.monthly_output_tokens_1k.unwrap_or(0.0).max(0.0);
            unit * tokens_k * qty * preset_factor
        }
        PriceUnit::PerGb => {
            let gb = usage.data_transfer_gb.unwrap_or(100.0).max(0.0);
            unit * gb * qty * preset_factor
        }
        PriceUnit::PerLcuHour => {
            let lcu = usage.lcu_count.unwrap_or(1.0).max(0.0);
            unit * 730.0 * lcu * qty * preset_factor
        }
        PriceUnit::Free => 0.0,
    };
    let regional_est = est
        * if rate.unit == PriceUnit::PerHour || rate.unit == PriceUnit::PerLcuHour {
            1.0
        } else {
            region_mult
        };
    let _ = region;
    let min_v = round2(regional_est * 0.85);
    let est_v = round2(regional_est);
    let max_v = round2(regional_est * 1.25);
    Some((min_v, est_v, max_v, est))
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
