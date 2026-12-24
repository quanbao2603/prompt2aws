//! Bulk AWS Public Price List snapshot rate lookup and line-item calculation helpers.

use p2a_ports::{BulkPricingSnapshotData, BulkSkuRate, PriceUnit};
use p2a_schema::Node;

use super::unit_formula::{compute_price_unit_monthly, is_multi_az_db_or_cache, PriceFormulaInput};
use super::workload::{NodeUsageProfile, PriceBasis, WorkloadPreset};
use super::{round2, NodeCostLine};

pub(super) fn find_bulk_rate_by_sku<'a>(
    snap: &'a BulkPricingSnapshotData,
    region: &str,
    sku: &str,
    preferred: Option<&str>,
) -> Option<&'a BulkSkuRate> {
    let svcs = snap.region_rates.get(region)?;
    let matches = |r: &&BulkSkuRate| {
        r.sku_code
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(sku))
    };
    if let Some(rate) = preferred.and_then(|code| svcs.get(code)).filter(matches) {
        return Some(rate);
    }
    svcs.values().find(matches)
}

pub(super) fn try_build_bulk_line(
    node: &Node,
    service_key: &str,
    rate: &BulkSkuRate,
    region: &str,
    qty: f64,
    region_mult: f64,
    preset: WorkloadPreset,
) -> Option<NodeCostLine> {
    let usage = NodeUsageProfile::from_node(node);
    let computed =
        compute_bulk_snapshot_rate(rate, service_key, region, qty, region_mult, preset, &usage)?;
    Some(NodeCostLine {
        node_id: node.id.clone(),
        label: node.label.clone(),
        service_key: service_key.to_string(),
        sku: rate.sku_code.clone(),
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
        formula_breakdown: computed.3,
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
) -> Option<(f64, f64, f64, String)> {
    let az_factor = if is_multi_az_db_or_cache(service_slug) && usage.multi_az {
        2.0
    } else {
        1.0
    };
    let preset_factor = preset.default_scale_factor();
    let unit = rate.unit_price_usd;
    if !unit.is_finite() || unit < 0.0 {
        return None;
    }
    let est = compute_price_unit_monthly(&PriceFormulaInput {
        unit: rate.unit,
        unit_price_usd: unit,
        hourly_fallback: unit,
        monthly_fallback: 0.0,
        usage,
        qty,
        preset_factor,
        multi_az_factor: az_factor,
    });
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
    let mut formula = match rate.unit {
        PriceUnit::PerHour => format!(
            "{} ({region}) AWS Bulk ${unit:.4}/hr x 730h x qty {qty:.2}",
            service_slug
        ),
        PriceUnit::PerGbMonth => format!(
            "{} ({region}) AWS Bulk ${unit:.4}/GB-mo x {:.0} GB x qty {qty:.2}",
            service_slug,
            usage.storage_gb.unwrap_or(50.0).max(0.0)
        ),
        PriceUnit::PerMillionRequests => format!(
            "{} ({region}) AWS Bulk ${unit:.4}/1M req x {:.2}M x qty {qty:.2}",
            service_slug,
            usage.requests_per_month.unwrap_or(1_000_000.0).max(0.0) / 1_000_000.0
        ),
        PriceUnit::Per1kTokens => format!(
            "{} ({region}) AWS Bulk ${unit:.4}/1K tok x {:.1}K x qty {qty:.2}",
            service_slug,
            usage.monthly_input_tokens_1k.unwrap_or(0.0).max(0.0)
                + usage.monthly_output_tokens_1k.unwrap_or(0.0).max(0.0)
        ),
        PriceUnit::PerGb => format!(
            "{} ({region}) AWS Bulk ${unit:.4}/GB x {:.0} GB x qty {qty:.2}",
            service_slug,
            usage.data_transfer_gb.unwrap_or(100.0).max(0.0)
        ),
        PriceUnit::PerLcuHour => format!(
            "{} ({region}) AWS Bulk ${unit:.4}/LCU-hr x 730h x {:.1} LCU x qty {qty:.2}",
            service_slug,
            usage.lcu_count.unwrap_or(1.0).max(0.0)
        ),
        PriceUnit::Free => format!("{} ({region}) AWS Bulk $0.00/mo", service_slug),
    };
    if (preset_factor - 1.0).abs() > 1e-6 {
        formula.push_str(&format!(
            " x preset {} ({preset_factor:.2}x)",
            preset.as_str()
        ));
    }
    if (az_factor - 1.0).abs() > 1e-6 {
        formula.push_str(" x Multi-AZ (2x)");
    }
    if service_slug == "elb" && rate.unit == PriceUnit::PerHour {
        formula.push_str(" (fixed base; excl. LCU)");
    }
    Some((min_v, est_v, max_v, formula))
}
