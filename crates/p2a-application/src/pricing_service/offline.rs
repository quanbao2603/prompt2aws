//! Offline AWS cost estimation (`CORE-P1-4`, Wave P1).

use std::collections::{BTreeMap, BTreeSet};

use p2a_ports::BulkPricingSnapshotData;
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument, Node};

use super::node_plan::{
    container_parent_map, resolve_explicit_sku, resolve_node_quantity, resolve_region,
    rollup_container_ancestors, select_target_pages, shared_resource_dedup_key,
    validate_what_if_quantities,
};
use super::offline_bulk::{find_bulk_rate_by_sku, try_build_bulk_line};
use super::rates::{
    baseline_service_entry, compute_price_table_hash, embedded_snapshot_date,
    lookup_sku_unit_price_usd, region_multiplier_for, BillingModel,
};
use super::unit_formula::is_multi_az_db_or_cache;
use super::workload::{
    compute_metadata_adjusted_cost, MetadataCostInput, NodeUsageProfile, PriceBasis,
};
use super::{
    round2, NodeCostLine, PricingEstimateOptions, PricingReport, OFFLINE_PRICE_TTL_DAYS,
    PRICING_ENGINE_VERSION,
};
use crate::ApplicationError;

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

#[derive(Default)]
struct OfflineAccum {
    line_items: Vec<NodeCostLine>,
    totals_by_container: BTreeMap<String, f64>,
    total_min: f64,
    total_est: f64,
    total_max: f64,
}

impl OfflineAccum {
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
    validate_what_if_quantities(options)?;
    let canonical = canonicalize_document(doc);
    let topo_fp = fingerprint_topology(&canonical)?;
    let target_pages = select_target_pages(&canonical, options)?;
    let region = resolve_region(&canonical, options.region.as_deref()).to_string();
    let currency = canonical
        .profiles
        .pricing
        .as_ref()
        .and_then(|p| p.currency.clone())
        .unwrap_or_else(|| "USD".to_string());
    let region_mult = region_multiplier_for(region.as_str());
    let preset = options.workload_preset;

    let mut accum = OfflineAccum::default();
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
            let explicit_sku = resolve_explicit_sku(node, what_if);
            let service_slug = node
                .catalog_ref
                .as_ref()
                .map(|c| c.slug.as_str())
                .unwrap_or(node.id.as_str());
            let usage = NodeUsageProfile::from_node(node);

            if let Some(sku) = explicit_sku {
                if let Some((min_u, est_u, max_u, assumption)) = lookup_sku_unit_price_usd(sku) {
                    let multi_az_factor = if is_multi_az_db_or_cache(service_slug) && usage.multi_az
                    {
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
                            formula_breakdown: {
                                let base = format!("{sku} ({region}) ${est_u:.2}/mo x qty {qty:.2} x region {region_mult:.2}x{az_note}");
                                if assumption.trim().is_empty() || base.contains(assumption.trim()) {
                                    base
                                } else {
                                    format!("{base} — {}", assumption.trim())
                                }
                            },
                        },
                    );
                } else {
                    let entry = baseline_service_entry(service_slug);
                    let bulk_line = bulk_snapshot.and_then(|snap| {
                        let rate = find_bulk_rate_by_sku(
                            snap,
                            region.as_str(),
                            sku,
                            entry.map(|e| e.aws_service_code.as_str()),
                        )?;
                        try_build_bulk_line(
                            node,
                            entry.map_or(service_slug, |e| e.id.as_str()),
                            rate,
                            region.as_str(),
                            qty,
                            region_mult,
                            preset,
                        )
                    });
                    if let Some(mut line) = bulk_line {
                        line.sku = Some(sku.to_string());
                        accum.push_node(node, &parent_by_container, line);
                    } else {
                        unknown_sku_node_ids.push(node.id.clone());
                    }
                }
                continue;
            }

            let Some(entry) = baseline_service_entry(service_slug) else {
                unpriced_node_ids.push(node.id.clone());
                continue;
            };

            if entry.billing_model != BillingModel::Free {
                if let Some(snap) = bulk_snapshot {
                    if let Some(rate) = snap
                        .region_rates
                        .get(region.as_str())
                        .and_then(|svcs| svcs.get(entry.aws_service_code.as_str()))
                    {
                        if let Some(mut line) = try_build_bulk_line(
                            node,
                            entry.id.as_str(),
                            rate,
                            region.as_str(),
                            qty,
                            region_mult,
                            preset,
                        ) {
                            line.sku.get_or_insert_with(|| entry.default_sku.clone());
                            accum.push_node(node, &parent_by_container, line);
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
                    service_key,
                    sku: Some(entry.default_sku.clone()),
                    quantity: Some(qty),
                    unit_monthly_usd,
                    monthly_usd_min: computed.min_usd,
                    monthly_usd_est: computed.est_usd,
                    monthly_usd_max: computed.max_usd,
                    assumption: entry.assumption.clone(),
                    price_basis,
                    billing_unit: computed.billing_unit,
                    formula_breakdown: if computed.is_free
                        || entry.assumption.trim().is_empty()
                        || computed.formula_breakdown.contains(entry.assumption.trim())
                    {
                        computed.formula_breakdown
                    } else {
                        format!(
                            "{} — {}",
                            computed.formula_breakdown,
                            entry.assumption.trim()
                        )
                    },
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
