//! Unified pricing unit formulas and Multi-AZ database/cache classification (`S3-4`).
//!
//! Single source of truth shared by `offline.rs`, `offline_bulk.rs`, `workload.rs`, and `online.rs`.

use p2a_ports::PriceUnit;

use super::workload::NodeUsageProfile;

pub(super) use super::workload::is_multi_az_db_or_cache;

/// Structured inputs for unit-based monthly cost calculation (keeps function arity <= 7).
pub(super) struct PriceFormulaInput<'a> {
    pub unit: PriceUnit,
    pub unit_price_usd: f64,
    pub hourly_fallback: f64,
    pub monthly_fallback: f64,
    pub usage: &'a NodeUsageProfile,
    pub qty: f64,
    pub preset_factor: f64,
    pub multi_az_factor: f64,
}

/// Computes monthly USD estimate for a given [`PriceUnit`] formula.
pub(super) fn compute_price_unit_monthly(input: &PriceFormulaInput<'_>) -> f64 {
    let unit_price = if input.unit_price_usd.is_finite() && input.unit_price_usd >= 0.0 {
        input.unit_price_usd
    } else {
        input.hourly_fallback.max(0.0)
    };
    match input.unit {
        PriceUnit::PerHour => {
            unit_price * 730.0 * input.qty * input.multi_az_factor * input.preset_factor
        }
        PriceUnit::PerGbMonth => {
            let gb = input.usage.storage_gb.unwrap_or(50.0).max(0.0);
            unit_price * gb * input.qty * input.multi_az_factor * input.preset_factor
        }
        PriceUnit::PerMillionRequests => {
            let reqs = input
                .usage
                .requests_per_month
                .unwrap_or(1_000_000.0)
                .max(0.0);
            unit_price * (reqs / 1_000_000.0) * input.qty * input.preset_factor
        }
        PriceUnit::Per1kTokens => {
            let tokens_k = input.usage.monthly_input_tokens_1k.unwrap_or(0.0).max(0.0)
                + input.usage.monthly_output_tokens_1k.unwrap_or(0.0).max(0.0);
            if tokens_k == 0.0 {
                input.monthly_fallback * input.qty * input.preset_factor
            } else {
                unit_price * tokens_k * input.qty * input.preset_factor
            }
        }
        PriceUnit::PerGb => {
            let gb = input.usage.data_transfer_gb.unwrap_or(100.0).max(0.0);
            unit_price * gb * input.qty * input.preset_factor
        }
        PriceUnit::PerLcuHour => {
            let lcu = input.usage.lcu_count.unwrap_or(1.0).max(0.0);
            unit_price * 730.0 * lcu * input.qty * input.preset_factor
        }
        PriceUnit::Free => 0.0,
    }
}
