//! Before/after monthly cost delta computation for topology patch previews (§5 B1).

use std::collections::BTreeMap;

use p2a_schema::ArchitectureDocument;

use super::offline::estimate_offline_for_page;
use super::{CostDeltaReport, NodeCostLine, PricingEstimateOptions};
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
