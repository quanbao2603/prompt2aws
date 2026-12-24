//! Pure workload presets, pricing bases, and node metadata usage extraction (Wave P1).
//!
//! Zero OS/network/clock dependencies; computes deterministic AWS cost formulas from
//! `node.metadata`, `node.pricing.usage_profile`, and workload presets.

use std::collections::BTreeMap;

use p2a_schema::model::Node;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::rates::BillingModel;

/// Returns `true` when a service slug or AWS Price List `ServiceCode` represents a
/// managed database or cache eligible for Multi-AZ standby (2x) pricing.
pub(super) fn is_multi_az_db_or_cache(slug_or_service_code: &str) -> bool {
    let lower = slug_or_service_code.trim().to_ascii_lowercase();
    lower.contains("rds")
        || lower.contains("aurora")
        || lower.contains("elasticache")
        || lower.contains("neptune")
        || lower.contains("documentdb")
        || lower.contains("docdb")
}

/// Active workload profile preset controlling baseline scaling and default usage assumptions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkloadPreset {
    DevMvp,
    Staging,
    #[default]
    Production,
    Custom,
}

impl WorkloadPreset {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DevMvp => "dev_mvp",
            Self::Staging => "staging",
            Self::Production => "production",
            Self::Custom => "custom",
        }
    }

    pub fn from_str_opt(raw: Option<&str>) -> Self {
        match raw
            .unwrap_or("production")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "dev_mvp" | "dev" | "mvp" | "lab" => Self::DevMvp,
            "staging" | "stage" => Self::Staging,
            "custom" => Self::Custom,
            _ => Self::Production,
        }
    }

    /// Baseline multiplier applied only when a node has no explicit usage metadata.
    pub const fn default_scale_factor(self) -> f64 {
        match self {
            Self::DevMvp => 0.25,
            Self::Staging => 0.6,
            Self::Production | Self::Custom => 1.0,
        }
    }
}

/// Transparent provenance of the unit price used for a `NodeCostLine` (Wave P1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriceBasis {
    AwsLiveApi,
    AwsBulkSnapshot,
    #[default]
    EmbeddedOfficialSnapshot,
    FreeTierZero,
}

impl PriceBasis {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AwsLiveApi => "aws_live_api",
            Self::AwsBulkSnapshot => "aws_bulk_snapshot",
            Self::EmbeddedOfficialSnapshot => "embedded_official_snapshot",
            Self::FreeTierZero => "free_tier_zero",
        }
    }
}

/// Extracted usage & architecture posture fields from `node.metadata` + `node.pricing.usage_profile`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct NodeUsageProfile {
    pub multi_az: bool,
    pub storage_gb: Option<f64>,
    pub requests_per_month: Option<f64>,
    pub avg_duration_ms: Option<f64>,
    pub memory_mb: Option<f64>,
    pub monthly_input_tokens_1k: Option<f64>,
    pub monthly_output_tokens_1k: Option<f64>,
    pub data_transfer_gb: Option<f64>,
    pub lcu_count: Option<f64>,
    pub database_engine: Option<String>,
    pub storage_class: Option<String>,
}

impl NodeUsageProfile {
    pub fn from_node(node: &Node) -> Self {
        let usage = node.pricing.as_ref().map(|p| &p.usage_profile);
        let meta = &node.metadata;

        let multi_az = bool_of(meta.get("multi_az"))
            .or_else(|| usage.and_then(|u| bool_of(u.get("multi_az"))))
            .or_else(|| {
                meta.get("deployment_option")
                    .and_then(Value::as_str)
                    .map(|s| s.eq_ignore_ascii_case("multi-az"))
            })
            .unwrap_or(false);

        Self {
            multi_az,
            storage_gb: f64_of(meta.get("storage_gb"))
                .or_else(|| usage.and_then(|u| f64_of(u.get("storage_gb")))),
            requests_per_month: f64_of(meta.get("requests_per_month"))
                .or_else(|| usage.and_then(|u| f64_of(u.get("requests_per_month")))),
            avg_duration_ms: f64_of(meta.get("avg_duration_ms"))
                .or_else(|| usage.and_then(|u| f64_of(u.get("avg_duration_ms")))),
            memory_mb: f64_of(meta.get("memory_mb"))
                .or_else(|| usage.and_then(|u| f64_of(u.get("memory_mb")))),
            monthly_input_tokens_1k: f64_of(meta.get("monthly_input_tokens_1k"))
                .or_else(|| usage.and_then(|u| f64_of(u.get("monthly_input_tokens_1k")))),
            monthly_output_tokens_1k: f64_of(meta.get("monthly_output_tokens_1k"))
                .or_else(|| usage.and_then(|u| f64_of(u.get("monthly_output_tokens_1k")))),
            data_transfer_gb: f64_of(meta.get("data_transfer_gb"))
                .or_else(|| usage.and_then(|u| f64_of(u.get("data_transfer_gb")))),
            lcu_count: f64_of(meta.get("lcu_count"))
                .or_else(|| usage.and_then(|u| f64_of(u.get("lcu_count")))),
            database_engine: str_of(meta.get("engine"))
                .or_else(|| str_of(meta.get("database_engine")))
                .or_else(|| usage.and_then(|u| str_of(u.get("database_engine")))),
            storage_class: str_of(meta.get("storage_class"))
                .or_else(|| usage.and_then(|u| str_of(u.get("storage_class")))),
        }
    }
}

/// Outcome of applying metadata + workload preset formulas to one node's baseline price range.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ComputedNodeCost {
    pub min_usd: f64,
    pub est_usd: f64,
    pub max_usd: f64,
    pub billing_unit: String,
    pub formula_breakdown: String,
    pub is_free: bool,
}

/// Structured input for [`compute_metadata_adjusted_cost`] (keeps argument count <= 7).
pub(super) struct MetadataCostInput<'a> {
    pub service_slug: &'a str,
    pub service_key: &'a str,
    pub region: &'a str,
    pub base_min: f64,
    pub base_est: f64,
    pub base_max: f64,
    pub billing_model: BillingModel,
    pub billing_unit: Option<&'a str>,
    pub region_overrides: &'a BTreeMap<String, f64>,
    pub qty: f64,
    pub region_mult: f64,
    pub preset: WorkloadPreset,
    pub usage: &'a NodeUsageProfile,
}

/// Applies workload preset and node metadata/usage formulas to compute monthly cost + transparent formula.
pub(super) fn compute_metadata_adjusted_cost(input: MetadataCostInput<'_>) -> ComputedNodeCost {
    if input.billing_model == BillingModel::Free {
        return ComputedNodeCost {
            min_usd: 0.0,
            est_usd: 0.0,
            max_usd: 0.0,
            billing_unit: "Free".to_string(),
            formula_breakdown: format!("{} — Free AWS tier ($0.00/mo)", input.service_key),
            is_free: true,
        };
    }

    let leaf = input.service_slug.to_ascii_lowercase();
    let default_unit = input.billing_unit.unwrap_or("Unit");
    let preset_factor = input.preset.default_scale_factor();

    // 1. Multi-AZ standby multiplier for managed databases / caches (Wave P1).
    let multi_az_factor = if is_multi_az_db_or_cache(&leaf) && input.usage.multi_az {
        2.0
    } else {
        1.0
    };

    // 2. Metadata-driven explicit usage formulas when usage metadata is provided.
    if let Some(computed) = compute_explicit_usage_formula(
        &leaf,
        input.region,
        input.region_mult,
        input.qty,
        input.usage,
        multi_az_factor,
    ) {
        return computed;
    }

    // 3. Baseline embedded table price scaled by qty, region, preset, and Multi-AZ factor.
    let effective_region_mult = input
        .region_overrides
        .get(input.region)
        .copied()
        .unwrap_or(input.region_mult);
    let mult = effective_region_mult * input.qty * preset_factor * multi_az_factor;
    let min_usd = round2(input.base_min * mult);
    let est_usd = round2(input.base_est * mult);
    let max_usd = round2(input.base_max * mult);

    let mut formula = format!(
        "{} ({}) base ${:.2}/mo x qty {:.2}",
        input.service_key, input.region, input.base_est, input.qty
    );
    if (effective_region_mult - 1.0).abs() > 1e-6 {
        formula.push_str(&format!(" x region {effective_region_mult:.2}x"));
    }
    if (preset_factor - 1.0).abs() > 1e-6 {
        formula.push_str(&format!(
            " x preset {} ({preset_factor:.2}x)",
            input.preset.as_str()
        ));
    }
    if (multi_az_factor - 1.0).abs() > 1e-6 {
        formula.push_str(" x Multi-AZ standby (2x)");
    }

    ComputedNodeCost {
        min_usd,
        est_usd,
        max_usd,
        billing_unit: default_unit.to_string(),
        formula_breakdown: formula,
        is_free: false,
    }
}

/// Computes explicit metadata/usage formulas when node supplies `storage_gb`, `requests_per_month`,
/// Bedrock token counts, or `data_transfer_gb`.
fn compute_explicit_usage_formula(
    leaf: &str,
    region: &str,
    region_mult: f64,
    qty: f64,
    usage: &NodeUsageProfile,
    multi_az_factor: f64,
) -> Option<ComputedNodeCost> {
    // Bedrock / GenAI token pricing
    if leaf.contains("bedrock")
        && (usage.monthly_input_tokens_1k.is_some() || usage.monthly_output_tokens_1k.is_some())
    {
        let input_k = usage.monthly_input_tokens_1k.unwrap_or(0.0).max(0.0);
        let output_k = usage.monthly_output_tokens_1k.unwrap_or(0.0).max(0.0);
        let est = (input_k * 0.003 + output_k * 0.015) * qty * region_mult;
        return Some(ComputedNodeCost {
            min_usd: round2(est * 0.85),
            est_usd: round2(est),
            max_usd: round2(est * 1.25),
            billing_unit: "1K Tokens".to_string(),
            formula_breakdown: format!(
                "{input_k:.1}K input x $0.003/1K + {output_k:.1}K output x $0.015/1K ({region}) x qty {qty:.2}"
            ),
            is_free: false,
        });
    }

    // Storage-driven services
    if let Some(gb) = usage.storage_gb.filter(|v| v.is_finite() && *v >= 0.0) {
        let rate_per_gb = if leaf.contains("s3") || leaf.contains("simple-storage") {
            Some(0.023)
        } else if leaf.contains("ebs") {
            Some(0.080)
        } else if leaf.contains("efs") {
            Some(0.300)
        } else if leaf.contains("rds") || leaf.contains("documentdb") || leaf.contains("aurora") {
            Some(0.115)
        } else if leaf.contains("dynamodb") {
            Some(0.250)
        } else if leaf.contains("cloudwatch") {
            Some(0.500)
        } else if leaf.contains("backup") {
            Some(0.050)
        } else {
            None
        };
        if let Some(rate) = rate_per_gb {
            let est = gb * rate * region_mult * qty * multi_az_factor;
            let az_note = if (multi_az_factor - 1.0).abs() > 1e-6 {
                " x Multi-AZ (2x)"
            } else {
                ""
            };
            return Some(ComputedNodeCost {
                min_usd: round2(est * 0.85),
                est_usd: round2(est),
                max_usd: round2(est * 1.25),
                billing_unit: "GB-Mo".to_string(),
                formula_breakdown: format!(
                    "{gb:.1} GB x ${rate:.3}/GB-mo ({region}) x qty {qty:.2}{az_note}"
                ),
                is_free: false,
            });
        }
    }

    // Request-driven services
    if let Some(reqs) = usage
        .requests_per_month
        .filter(|v| v.is_finite() && *v >= 0.0)
    {
        let rate_per_million = if leaf.contains("lambda") {
            Some(0.20)
        } else if leaf.contains("api-gateway") || leaf.contains("apigateway") {
            Some(3.50)
        } else if leaf.contains("sqs") || leaf.contains("simple-queue") {
            Some(0.40)
        } else if leaf.contains("sns") || leaf.contains("simple-notification") {
            Some(0.50)
        } else if leaf.contains("eventbridge") || leaf.contains("events") {
            Some(1.00)
        } else if leaf.contains("dynamodb") {
            Some(1.25)
        } else {
            None
        };
        if let Some(rate) = rate_per_million {
            let millions = reqs / 1_000_000.0;
            let est = millions * rate * qty * region_mult;
            let compute_extra = if leaf.contains("lambda") {
                let mem = usage.memory_mb.unwrap_or(512.0).clamp(128.0, 10_240.0);
                let dur = usage.avg_duration_ms.unwrap_or(200.0).clamp(1.0, 900_000.0);
                reqs * (mem / 1024.0) * (dur / 1000.0) * 0.0000166667
            } else {
                0.0
            };
            let total = est + compute_extra;
            return Some(ComputedNodeCost {
                min_usd: round2(total * 0.85),
                est_usd: round2(total),
                max_usd: round2(total * 1.25),
                billing_unit: "1M Requests".to_string(),
                formula_breakdown: format!(
                    "{millions:.2}M req x ${rate:.2}/1M ({region}) x qty {qty:.2}"
                ),
                is_free: false,
            });
        }
    }

    // Data transfer driven (CloudFront / NAT Gateway)
    if let Some(gb) = usage
        .data_transfer_gb
        .filter(|v| v.is_finite() && *v >= 0.0)
    {
        let rate_per_gb = if leaf.contains("cloudfront") {
            Some(0.085)
        } else if leaf.contains("nat") {
            Some(0.045)
        } else {
            None
        };
        if let Some(rate) = rate_per_gb {
            let est = gb * rate * qty * region_mult;
            return Some(ComputedNodeCost {
                min_usd: round2(est * 0.85),
                est_usd: round2(est),
                max_usd: round2(est * 1.25),
                billing_unit: "GB".to_string(),
                formula_breakdown: format!("{gb:.1} GB x ${rate:.3}/GB ({region}) x qty {qty:.2}"),
                is_free: false,
            });
        }
    }

    None
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn bool_of(v: Option<&Value>) -> Option<bool> {
    match v? {
        Value::Bool(b) => Some(*b),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "enabled" | "1" => Some(true),
            "false" | "no" | "disabled" | "0" => Some(false),
            _ => None,
        },
        Value::Number(n) => n.as_f64().map(|x| x != 0.0),
        _ => None,
    }
}

fn f64_of(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|x| x.is_finite()),
        _ => None,
    }
}

fn str_of(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?.trim();
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}
