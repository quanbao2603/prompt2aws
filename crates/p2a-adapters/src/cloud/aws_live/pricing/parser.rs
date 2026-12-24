//! AWS Price List API `GetProducts` unit-aware response parser (Wave P2).
//!
//! Enforces canonical unit semantics (`PriceUnit`), NEVER multiplying non-hourly
//! units by `730.0`, and extracts `sku_code`, `unit_price_usd`, and `aws_description`.

use p2a_ports::{PriceQuote, PriceUnit};
use serde_json::Value;

/// Best normalized quote candidate parsed from one `GetProducts` response page.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedQuoteCandidate {
    pub unit: PriceUnit,
    pub unit_price_usd: f64,
    pub sku_code: Option<String>,
    pub aws_description: String,
    pub score: (u8, u8, u8, u8, u8, u8),
}

/// Parses the preferred quote candidate from an AWS `GetProducts` response body.
pub fn parse_get_products_candidate(body: &Value) -> Option<ParsedQuoteCandidate> {
    let items = body.get("PriceList").and_then(Value::as_array)?;
    let mut best: Option<ParsedQuoteCandidate> = None;
    for item in items {
        let owned;
        let obj = match item {
            Value::String(raw) => {
                owned = serde_json::from_str::<Value>(raw).ok()?;
                &owned
            }
            Value::Object(_) => item,
            _ => continue,
        };
        if let Some(candidate) = extract_item_candidate(obj) {
            if best
                .as_ref()
                .is_none_or(|best_c| candidate.score > best_c.score)
            {
                best = Some(candidate);
            }
        }
    }
    best
}

/// Builds a `PriceQuote` from a parsed candidate, applying canonical unit semantics.
///
/// Only `PriceUnit::PerHour` computes `hourly_usd` and `monthly_usd_est = hourly * 730.0`;
/// non-hourly units keep `hourly_usd = 0.0`, `monthly_usd_est = 0.0`, and expose the true
/// unit rate via `unit_price_usd` + `unit` for pure core computation.
pub fn build_price_quote(
    service_code: String,
    region: String,
    candidate: ParsedQuoteCandidate,
    effective_date: String,
) -> PriceQuote {
    let hourly_usd = if candidate.unit == PriceUnit::PerHour {
        candidate.unit_price_usd
    } else {
        0.0
    };
    let monthly_usd_est = if candidate.unit == PriceUnit::PerHour {
        round2(candidate.unit_price_usd * 730.0)
    } else {
        0.0
    };
    PriceQuote {
        service_code,
        region,
        hourly_usd,
        monthly_usd_est,
        source: "aws-pricing-api-live".to_string(),
        effective_date,
        unit: candidate.unit,
        unit_price_usd: candidate.unit_price_usd,
        sku_code: candidate.sku_code,
        aws_description: candidate.aws_description,
    }
}

/// Backward-compatible hourly parser used by existing unit tests: returns `unit_price_usd`
/// only when the best candidate is `PriceUnit::PerHour`.
pub fn parse_get_products_hourly_usd(body: &Value) -> Option<f64> {
    let candidate = parse_get_products_candidate(body)?;
    if candidate.unit == PriceUnit::PerHour {
        Some(candidate.unit_price_usd)
    } else {
        None
    }
}

fn extract_item_candidate(obj: &Value) -> Option<ParsedQuoteCandidate> {
    let attrs = obj.pointer("/product/attributes");
    let os_score = match attrs
        .and_then(|a| a.get("operatingSystem"))
        .and_then(Value::as_str)
    {
        None | Some("Linux") | Some("NA") => 2,
        Some(_) => 0,
    };
    let tenancy_score = match attrs.and_then(|a| a.get("tenancy")).and_then(Value::as_str) {
        None | Some("Shared") | Some("NA") => 2,
        Some(_) => 0,
    };
    let sw_ok = matches!(
        attrs
            .and_then(|a| a.get("preInstalledSw"))
            .and_then(Value::as_str),
        None | Some("NA")
    );
    let cap_ok = matches!(
        attrs
            .and_then(|a| a.get("capacitystatus"))
            .and_then(Value::as_str),
        None | Some("Used") | Some("NA")
    );
    let attr_tier = if os_score == 2 && tenancy_score == 2 && sw_ok && cap_ok {
        2
    } else if tenancy_score == 2 && sw_ok && cap_ok {
        1
    } else {
        0
    };

    let sku_code = obj
        .get("sku")
        .and_then(Value::as_str)
        .or_else(|| obj.pointer("/product/sku").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let product_desc = obj
        .pointer("/product/description")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();

    let offers = obj.pointer("/terms/OnDemand").and_then(Value::as_object)?;
    let mut best: Option<ParsedQuoteCandidate> = None;
    for offer in offers.values() {
        let Some(dims) = offer.get("priceDimensions").and_then(Value::as_object) else {
            continue;
        };
        for dim in dims.values() {
            let Some(raw_usd) = dim.pointer("/pricePerUnit/USD").and_then(parse_usd_value) else {
                continue;
            };
            let raw_unit = dim.get("unit").and_then(Value::as_str).unwrap_or("");
            let Some((unit, unit_price_usd, unit_rank)) = normalize_unit(raw_usd, raw_unit) else {
                continue;
            };
            let pos_tier = u8::from(unit_price_usd > 0.0);
            let score = (pos_tier, attr_tier, unit_rank, os_score, tenancy_score, 1);
            let dim_desc = dim
                .get("description")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| product_desc.clone());
            let candidate = ParsedQuoteCandidate {
                unit,
                unit_price_usd,
                sku_code: sku_code.clone(),
                aws_description: dim_desc,
                score,
            };
            if best
                .as_ref()
                .is_none_or(|best_c| candidate.score > best_c.score)
            {
                best = Some(candidate);
            }
        }
    }
    best
}

fn normalize_unit(raw_usd: f64, raw_unit: &str) -> Option<(PriceUnit, f64, u8)> {
    let lower = raw_unit.trim().to_ascii_lowercase();
    if lower == "free" {
        return Some((PriceUnit::Free, 0.0, 3));
    }
    let unit = PriceUnit::from_raw_unit(raw_unit)?;
    let (normalized_price, unit_rank) = match unit {
        PriceUnit::PerHour => (raw_usd, 4),
        PriceUnit::PerGbMonth => (raw_usd, 3),
        PriceUnit::PerMillionRequests => {
            if lower.contains("million") || lower.starts_with("1m") {
                (raw_usd, 3)
            } else if lower.contains("1000") || lower.starts_with("1k") {
                (raw_usd * 1000.0, 2)
            } else {
                // AWS `Requests` unit is per single request -> normalize to per million.
                (raw_usd * 1_000_000.0, 3)
            }
        }
        PriceUnit::Per1kTokens => {
            if lower.contains("million") || lower.starts_with("1m") {
                (raw_usd / 1000.0, 2)
            } else if lower.contains("1000") || lower.contains("1k") {
                (raw_usd, 3)
            } else {
                // Raw per-token pricing -> normalize to per 1K tokens.
                (raw_usd * 1000.0, 3)
            }
        }
        PriceUnit::PerGb => (raw_usd, 2),
        PriceUnit::PerLcuHour => (raw_usd, 2),
        PriceUnit::Free => (0.0, 3),
    };
    if unit == PriceUnit::Free || raw_usd == 0.0 {
        return Some((PriceUnit::Free, 0.0, 3));
    }
    Some((unit, normalized_price, unit_rank))
}

fn parse_usd_value(v: &Value) -> Option<f64> {
    let parsed = match v {
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    (parsed.is_finite() && parsed >= 0.0).then_some(parsed)
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parser_prefers_linux_shared_positive_and_never_multiplies_non_hourly_by_730(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let free_tier_sku = json!({
            "product": { "attributes": { "operatingSystem": "Linux", "tenancy": "Shared", "preInstalledSw": "NA", "capacitystatus": "Used" } },
            "terms": { "OnDemand": { "OFFER_FREE": { "priceDimensions": { "DIM_0": { "unit": "Hrs", "pricePerUnit": { "USD": "0.0000000000" } } } } } }
        }).to_string();
        let windows_sku = json!({
            "product": { "attributes": { "operatingSystem": "Windows", "tenancy": "Shared", "preInstalledSw": "NA", "capacitystatus": "Used" } },
            "terms": { "OnDemand": { "OFFER_WIN": { "priceDimensions": { "DIM_WIN": { "unit": "Hrs", "pricePerUnit": { "USD": "0.0832000000" } } } } } }
        }).to_string();
        let linux_sku = json!({
            "sku": "SKU_LNX_T3M",
            "product": {
                "attributes": { "operatingSystem": "Linux", "tenancy": "Shared", "preInstalledSw": "NA", "capacitystatus": "Used" },
                "description": "t3.medium Linux"
            },
            "terms": { "OnDemand": { "OFFER_LNX": { "priceDimensions": { "DIM_LNX": { "unit": "Hrs", "pricePerUnit": { "USD": "0.0416000000" }, "description": "$0.0416 per On Demand Linux t3.medium" } } } } }
        }).to_string();

        let body = json!({ "PriceList": [free_tier_sku, windows_sku, linux_sku] });
        let Some(candidate) = parse_get_products_candidate(&body) else {
            return Err("expected candidate".into());
        };
        assert_eq!(candidate.unit, PriceUnit::PerHour);
        assert!((candidate.unit_price_usd - 0.0416).abs() < 1e-6);
        assert_eq!(candidate.sku_code.as_deref(), Some("SKU_LNX_T3M"));
        let quote = build_price_quote(
            "AmazonEC2".to_string(),
            "us-east-1".to_string(),
            candidate,
            "2026-12-01".to_string(),
        );
        assert!((quote.monthly_usd_est - 30.37).abs() < 0.01);

        // Synthetic non-AWS `hourly_usd` shortcut must NOT be accepted in production parser.
        let legacy_shortcut = json!({ "PriceList": [{ "hourly_usd": 0.05 }] });
        assert_eq!(parse_get_products_hourly_usd(&legacy_shortcut), None);
        Ok(())
    }

    #[test]
    fn parser_normalizes_gb_mo_requests_and_1k_tokens_without_730x_bug(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let s3_item = json!({
            "sku": "SKU_S3_STD",
            "product": { "attributes": { "storageClass": "General Purpose", "volumeType": "Standard" } },
            "terms": { "OnDemand": { "OFFER_S3": { "priceDimensions": { "DIM_S3": { "unit": "GB-Mo", "pricePerUnit": { "USD": "0.023" }, "description": "$0.023 per GB-Mo" } } } } }
        });
        let Some(s3_cand) = parse_get_products_candidate(&json!({ "PriceList": [s3_item] })) else {
            return Err("expected s3 candidate".into());
        };
        let s3_quote = build_price_quote(
            "AmazonS3".to_string(),
            "us-east-1".to_string(),
            s3_cand,
            "2026-12-01".to_string(),
        );
        assert_eq!(s3_quote.unit, PriceUnit::PerGbMonth);
        assert!((s3_quote.unit_price_usd - 0.023).abs() < 1e-9);
        assert_eq!(s3_quote.hourly_usd, 0.0);
        assert_eq!(s3_quote.monthly_usd_est, 0.0);

        let lambda_item = json!({
            "sku": "SKU_LAMBDA_REQ",
            "product": { "attributes": { "group": "AWSLambda-Requests" } },
            "terms": { "OnDemand": { "OFFER_L": { "priceDimensions": { "DIM_L": { "unit": "Requests", "pricePerUnit": { "USD": "0.0000002000" } } } } } }
        });
        let Some(lambda_cand) =
            parse_get_products_candidate(&json!({ "PriceList": [lambda_item] }))
        else {
            return Err("expected lambda candidate".into());
        };
        let lambda_quote = build_price_quote(
            "AWSLambda".to_string(),
            "us-east-1".to_string(),
            lambda_cand,
            "2026-12-01".to_string(),
        );
        assert_eq!(lambda_quote.unit, PriceUnit::PerMillionRequests);
        assert!((lambda_quote.unit_price_usd - 0.20).abs() < 1e-6);
        assert_eq!(lambda_quote.monthly_usd_est, 0.0);

        let bedrock_item = json!({
            "sku": "SKU_BR_IN",
            "product": { "attributes": { "usagetype": "USE1-InputTokenCount" } },
            "terms": { "OnDemand": { "OFFER_BR": { "priceDimensions": { "DIM_BR": { "unit": "1K tokens", "pricePerUnit": { "USD": "0.003" } } } } } }
        });
        let Some(br_cand) = parse_get_products_candidate(&json!({ "PriceList": [bedrock_item] }))
        else {
            return Err("expected bedrock candidate".into());
        };
        let br_quote = build_price_quote(
            "AmazonBedrock".to_string(),
            "us-east-1".to_string(),
            br_cand,
            "2026-12-01".to_string(),
        );
        assert_eq!(br_quote.unit, PriceUnit::Per1kTokens);
        assert!((br_quote.unit_price_usd - 0.003).abs() < 1e-9);
        assert_eq!(br_quote.monthly_usd_est, 0.0);
        Ok(())
    }
}
