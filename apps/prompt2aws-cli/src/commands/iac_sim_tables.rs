//! Formatted text tables for `prompt2aws price` (BOM + budget) and `prompt2aws simulate`
//! (bottlenecks + throughput/SLA + top traces) (`C-P1-3`, `C-P1-5`).

use std::collections::BTreeMap;

use p2a_application::{BudgetEstimateEvaluation, PricingReport, PricingWhatIfNodeOverride};
use p2a_schema::profiles::SimulationRun;

use crate::commands::CliFailure;

pub(super) fn print_pricing_bom_table(
    report: &PricingReport,
    budget_eval: &BudgetEstimateEvaluation,
) {
    println!(
        "Estimated monthly AWS cost ({}, {}): ${:.2} (range ${:.2} - ${:.2}) [source: {}]",
        report.region,
        report.currency,
        report.total_monthly_usd_est,
        report.total_monthly_usd_min,
        report.total_monthly_usd_max,
        report.price_source
    );
    if !report.line_items.is_empty() {
        println!(
            "  {:<24} | {:<24} | {:<28} | {:>10}",
            "Node", "Service", "Spec", "Est USD/mo"
        );
        println!("  {:-<24}-+-{:-<24}-+-{:-<28}-+-{:-<10}", "", "", "", "");
        for item in &report.line_items {
            let spec_short = if item.assumption.chars().count() > 28 {
                let prefix: String = item.assumption.chars().take(25).collect();
                format!("{prefix}...")
            } else {
                item.assumption.clone()
            };
            println!(
                "  {:<24} | {:<24} | {:<28} | {:>10.2}",
                truncate_col(&item.node_id, 24),
                truncate_col(&item.service_key, 24),
                spec_short,
                item.monthly_usd_est
            );
        }
    }
    if !report.unpriced_node_ids.is_empty() {
        println!("Unpriced nodes: {}", report.unpriced_node_ids.join(", "));
    }
    if !report.unknown_sku_node_ids.is_empty() {
        println!(
            "Unknown SKU nodes: {}",
            report.unknown_sku_node_ids.join(", ")
        );
    }
    print_budget_summary_line(budget_eval);
}

pub(super) fn print_budget_summary_line(eval: &BudgetEstimateEvaluation) {
    let eff = eval
        .effective_monthly_budget_usd
        .map_or_else(|| "none".to_string(), |v| format!("${v:.2}/mo"));
    println!(
        "  Budget Estimate: effective_monthly_budget={eff} | estimate_status={} | budget_evaluation={} | monthly_budget_estimate_enforced={} | monthly_budget_enforced={}",
        eval.estimate_status.as_str(),
        eval.budget_evaluation.as_str(),
        eval.monthly_budget_estimate_enforced,
        eval.monthly_budget_enforced,
    );
}

pub(super) fn print_simulation_tables(run: &SimulationRun) {
    if let Some(bottlenecks) = run
        .metrics
        .get("bottleneck_nodes")
        .and_then(|v| v.as_array())
    {
        if !bottlenecks.is_empty() {
            println!("  Bottlenecks:");
            println!("  {:<28} | {:>10} | {:>10}", "Node", "Queue", "Util");
            println!("  {:-<28}-+-{:-<10}-+-{:-<10}", "", "", "");
            for b in bottlenecks.iter().take(10) {
                let id = b
                    .get("node_id")
                    .and_then(|v| v.as_str())
                    .or_else(|| b.as_str())
                    .unwrap_or("-");
                let queue = b
                    .get("max_queue_depth")
                    .or_else(|| b.get("throttles"))
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-".to_string());
                let util = b
                    .get("utilization")
                    .and_then(|v| v.as_f64())
                    .map(|u| format!("{:.1}%", u * 100.0))
                    .unwrap_or_else(|| "-".to_string());
                println!(
                    "  {:<28} | {:>10} | {:>10}",
                    truncate_col(id, 28),
                    queue,
                    util
                );
            }
        }
    }
    if let Some(sla) = run.metrics.get("sla_met") {
        let rps = run
            .metrics
            .get("throughput_rps")
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".to_string());
        println!("  Throughput / SLA: throughput_rps={rps} sla_met={sla}");
    }
    if !run.traces.is_empty() {
        println!("  Top Traces ({} total):", run.traces.len());
        println!(
            "  {:<12} | {:<18} | {:<10} | Detail",
            "Time(us)", "Node", "Outcome"
        );
        println!("  {:-<12}-+-{:-<18}-+-{:-<10}-+-{:-<24}", "", "", "", "");
        for tr in run.traces.iter().take(10) {
            let time = tr
                .get("time_us")
                .or_else(|| tr.get("ts_us"))
                .or_else(|| tr.get("time_ms"))
                .or_else(|| tr.get("t"))
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".to_string());
            let node = tr
                .get("node_id")
                .or_else(|| tr.get("node"))
                .and_then(|v| v.as_str())
                .unwrap_or("-");
            let outcome = tr
                .get("outcome")
                .or_else(|| tr.get("status"))
                .or_else(|| tr.get("event"))
                .and_then(|v| v.as_str())
                .unwrap_or("-");
            let detail = tr
                .get("detail")
                .or_else(|| tr.get("message"))
                .and_then(|v| v.as_str())
                .unwrap_or("-");
            println!(
                "  {:<12} | {:<18} | {:<10} | {}",
                time,
                truncate_col(node, 18),
                truncate_col(outcome, 10),
                detail
            );
        }
    }
}

fn truncate_col(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let prefix: String = s.chars().take(max_chars.saturating_sub(3)).collect();
        format!("{prefix}...")
    }
}

pub(super) fn attach_budget_evaluation_json(
    mut val: serde_json::Value,
    eval: &BudgetEstimateEvaluation,
) -> Result<String, CliFailure> {
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "effective_monthly_budget_usd".to_string(),
            serde_json::json!(eval.effective_monthly_budget_usd),
        );
        obj.insert(
            "estimate_status".to_string(),
            serde_json::json!(eval.estimate_status),
        );
        obj.insert(
            "monthly_budget_estimate_enforced".to_string(),
            serde_json::json!(eval.monthly_budget_estimate_enforced),
        );
        obj.insert(
            "monthly_budget_enforced".to_string(),
            serde_json::json!(eval.monthly_budget_enforced),
        );
        obj.insert(
            "monthly_budget_advisory_mode".to_string(),
            serde_json::json!(eval.monthly_budget_advisory_mode),
        );
        obj.insert(
            "budget_evaluation".to_string(),
            serde_json::to_value(eval).map_err(|err| CliFailure::runtime(err.to_string()))?,
        );
    }
    serde_json::to_string_pretty(&val).map_err(|err| CliFailure::runtime(err.to_string()))
}

fn parse_what_if_quantity(raw_qty: &str) -> Result<f64, CliFailure> {
    let parsed: f64 = raw_qty.trim().parse().map_err(|err| {
        CliFailure::runtime(format!("invalid --what-if quantity '{raw_qty}': {err}"))
    })?;
    if !parsed.is_finite() || !(0.0..=10_000.0).contains(&parsed) {
        return Err(CliFailure::runtime(format!(
            "invalid --what-if quantity '{raw_qty}': must be finite within 0..=10000"
        )));
    }
    Ok(parsed)
}

pub(super) fn parse_what_if_overrides(
    specs: &[String],
) -> Result<BTreeMap<String, PricingWhatIfNodeOverride>, CliFailure> {
    let mut map: BTreeMap<String, PricingWhatIfNodeOverride> = BTreeMap::new();
    for raw in specs {
        if let Some((node_part, rest)) = raw.split_once('=') {
            let node_id = node_part.trim();
            if node_id.is_empty() || rest.trim().is_empty() {
                return Err(CliFailure::runtime(format!(
                    "invalid --what-if '{raw}': node ID and override value must not be empty"
                )));
            }
            let entry = map.entry(node_id.to_string()).or_default();
            for part in rest.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(sku) = part
                    .strip_prefix("sku:")
                    .or_else(|| part.strip_prefix("sku="))
                {
                    let trimmed = sku.trim();
                    if trimmed.is_empty() {
                        return Err(CliFailure::runtime(format!(
                            "invalid --what-if '{raw}': empty sku"
                        )));
                    }
                    entry.sku = Some(trimmed.to_string());
                } else if let Some(qty) = part
                    .strip_prefix("qty:")
                    .or_else(|| part.strip_prefix("qty="))
                {
                    entry.quantity = Some(parse_what_if_quantity(qty)?);
                } else {
                    entry.sku = Some(part.to_string());
                }
            }
        } else {
            let parts: Vec<&str> = raw.split(':').collect();
            if parts.len() < 2 || parts.len() > 3 {
                return Err(CliFailure::runtime(format!(
                    "invalid --what-if '{raw}': expected NODE_ID=sku:<SKU>|qty:<N> or <node_id>[:sku][:qty]"
                )));
            }
            let node_id = parts[0].trim();
            if node_id.is_empty() {
                return Err(CliFailure::runtime(format!(
                    "invalid --what-if '{raw}': node ID must not be empty"
                )));
            }
            let sku_part = parts[1].trim();
            let qty_part = parts.get(2).map(|s| s.trim()).unwrap_or("");
            if sku_part.is_empty() && qty_part.is_empty() {
                return Err(CliFailure::runtime(format!(
                    "invalid --what-if '{raw}': specify sku and/or qty"
                )));
            }
            let entry = map.entry(node_id.to_string()).or_default();
            if !sku_part.is_empty() {
                entry.sku = Some(sku_part.to_string());
            }
            if !qty_part.is_empty() {
                entry.quantity = Some(parse_what_if_quantity(qty_part)?);
            }
        }
    }
    Ok(map)
}
