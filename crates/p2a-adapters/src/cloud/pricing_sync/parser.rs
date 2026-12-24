//! Pure JSON parsers for AWS Public Bulk Price List Offer Index & per-service offer files.

use p2a_ports::{BulkSkuRate, PriceUnit};
use serde_json::Value;

/// Extracted publication metadata & best canonical OnDemand rate from one AWS bulk offer JSON file.
#[derive(Debug, Clone, PartialEq)]
pub struct BulkOfferExtract {
    pub publication_date: Option<String>,
    pub offer_version: Option<String>,
    pub rate: Option<BulkSkuRate>,
}

/// Extracts `publicationDate` from the root AWS Offer Index (`offers/v1.0/aws/index.json`).
pub fn parse_offer_index_publication_date(body: &Value) -> Option<String> {
    body.get("publicationDate")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Parses one service/region bulk offer JSON into the best canonical Linux/Shared/On-Demand rate.
pub fn parse_offer_rates(body: &Value) -> BulkOfferExtract {
    let publication_date = body
        .get("publicationDate")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let offer_version = body
        .get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let products = body.get("products").and_then(Value::as_object);
    let on_demand = body.pointer("/terms/OnDemand").and_then(Value::as_object);
    let (Some(products), Some(on_demand)) = (products, on_demand) else {
        return BulkOfferExtract {
            publication_date,
            offer_version,
            rate: None,
        };
    };

    type OfferScore = (u8, u8, u8, u8, u8);
    let mut best: Option<(OfferScore, BulkSkuRate)> = None;
    for (sku_key, product) in products {
        let attrs = product.get("attributes");
        let prod_score = product_score(attrs);
        let desc = product
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        for offer in on_demand.values() {
            let Some(offer_obj) = offer.as_object() else {
                continue;
            };
            for (sku_term_key, term_val) in offer_obj {
                if sku_term_key != sku_key && !sku_key.is_empty() {
                    continue;
                }
                let Some(dims) = term_val.get("priceDimensions").and_then(Value::as_object) else {
                    continue;
                };
                for dim in dims.values() {
                    let Some(usd) = dim.pointer("/pricePerUnit/USD").and_then(parse_usd) else {
                        continue;
                    };
                    let raw_unit = dim.get("unit").and_then(Value::as_str).unwrap_or("");
                    let Some(unit) = PriceUnit::from_raw_unit(raw_unit) else {
                        continue;
                    };
                    let (unit_price_usd, unit_rank) = normalize_unit_price(usd, unit, raw_unit);
                    let pos_rank = u8::from(unit_price_usd > 0.0);
                    let score = (
                        pos_rank,
                        prod_score,
                        unit_rank,
                        attr_os_score(attrs),
                        score_desc(&desc),
                    );
                    let dim_desc = dim
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| desc.clone());
                    let candidate = BulkSkuRate {
                        unit,
                        unit_price_usd,
                        sku_code: Some(sku_key.clone()),
                        description: dim_desc,
                    };
                    if best
                        .as_ref()
                        .is_none_or(|(best_score, _)| score > *best_score)
                    {
                        best = Some((score, candidate));
                    }
                }
            }
        }
    }

    BulkOfferExtract {
        publication_date,
        offer_version,
        rate: best.map(|(_, rate)| rate),
    }
}

fn parse_usd(v: &Value) -> Option<f64> {
    let parsed = match v {
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    (parsed.is_finite() && parsed >= 0.0).then_some(parsed)
}

pub(super) fn normalize_unit_price(usd: f64, unit: PriceUnit, raw_unit: &str) -> (f64, u8) {
    let lower = raw_unit.trim().to_ascii_lowercase();
    if unit == PriceUnit::PerMillionRequests {
        if lower.contains("million") || lower.starts_with("1m") {
            return (usd, 3);
        }
        if lower.contains("1000") || lower.starts_with("1k") {
            return (usd * 1000.0, 2);
        }
        // Raw per-request pricing -> convert to per-million requests.
        return (usd * 1_000_000.0, 1);
    }
    if unit == PriceUnit::Per1kTokens && lower.contains("million") {
        return (usd / 1000.0, 1);
    }
    let rank = match unit {
        PriceUnit::PerHour => 3,
        PriceUnit::PerGbMonth => 2,
        PriceUnit::PerMillionRequests | PriceUnit::Per1kTokens => 2,
        PriceUnit::PerGb | PriceUnit::PerLcuHour => 1,
        PriceUnit::Free => 0,
    };
    (usd, rank)
}

fn attr_os_score(attrs: Option<&Value>) -> u8 {
    let Some(a) = attrs else { return 2 };
    let os_ok = matches!(
        a.get("operatingSystem").and_then(Value::as_str),
        None | Some("Linux") | Some("NA")
    );
    let tenancy_ok = matches!(
        a.get("tenancy").and_then(Value::as_str),
        None | Some("Shared") | Some("NA")
    );
    let sw_ok = matches!(
        a.get("preInstalledSw").and_then(Value::as_str),
        None | Some("NA")
    );
    let cap_ok = matches!(
        a.get("capacitystatus").and_then(Value::as_str),
        None | Some("Used") | Some("NA")
    );
    let deploy_ok = matches!(
        a.get("deploymentOption").and_then(Value::as_str),
        None | Some("Single-AZ") | Some("NA")
    );
    u8::from(os_ok && tenancy_ok && sw_ok && cap_ok && deploy_ok)
}

fn product_score(attrs: Option<&Value>) -> u8 {
    let Some(a) = attrs else { return 2 };
    let storage_ok = matches!(
        a.get("storageClass").and_then(Value::as_str),
        None | Some("General Purpose") | Some("Standard") | Some("NA")
    );
    let usage_ok = match a.get("usagetype").and_then(Value::as_str) {
        None => true,
        Some(u) => {
            let l = u.to_ascii_lowercase();
            !l.contains("spot") && !l.contains("reserved")
        }
    };
    let engine_ok = matches!(
        a.get("databaseEngine").and_then(Value::as_str),
        None | Some("PostgreSQL") | Some("MySQL") | Some("Redis") | Some("Valkey") | Some("NA")
    );
    let engine_rank = if engine_ok { 2 } else { 1 };
    let base_rank = u8::from(storage_ok && usage_ok);
    base_rank.saturating_mul(2) + engine_rank
}

pub(super) fn instance_type_score(instance_type: Option<&str>) -> u8 {
    let Some(raw) = instance_type else { return 1 };
    let value = raw.trim().to_ascii_lowercase();
    if value.is_empty() || value == "na" {
        return 1;
    }
    if matches!(
        value.as_str(),
        "t3.medium" | "db.t4g.medium" | "cache.t3.micro"
    ) {
        return 5;
    }
    if matches!(
        value.as_str(),
        "t4g.medium" | "db.t3.medium" | "cache.t4g.micro"
    ) {
        return 4;
    }
    if matches!(value.as_str(), "t3.small" | "t3.micro" | "db.t4g.micro") {
        return 3;
    }
    if value.contains("metal")
        || ["24xlarge", "16xlarge", "12xlarge", "32xlarge", "48xlarge"]
            .iter()
            .any(|size| value.contains(size))
        || value.starts_with("u-")
        || value.starts_with("p4")
        || value.starts_with("p5")
    {
        return 0;
    }
    if value.starts_with("t3.")
        || value.starts_with("t4g.")
        || value == "m5.large"
        || value == "m6i.large"
        || value.starts_with("db.t3.")
        || value.starts_with("db.t4g.")
        || value.starts_with("cache.t3.")
        || value.starts_with("cache.t4g.")
    {
        return 2;
    }
    1
}

pub(super) fn score_desc(desc: &str) -> u8 {
    let lower = desc.to_ascii_lowercase();
    if lower.contains("spot")
        || lower.contains("reserved")
        || lower.contains("dedicated")
        || lower.contains("extended support")
    {
        0
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_offer_rates_handles_hrs_gb_mo_requests_and_tokens(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let body = json!({
            "publicationDate": "2026-12-01T00:00:00Z",
            "version": "20261201000000",
            "products": {
                "SKU_LNX": {
                    "sku": "SKU_LNX",
                    "productFamily": "Compute Instance",
                    "attributes": {
                        "operatingSystem": "Linux",
                        "tenancy": "Shared",
                        "preInstalledSw": "NA",
                        "capacitystatus": "Used",
                        "deploymentOption": "Single-AZ"
                    },
                    "description": "Linux t3.medium"
                },
                "SKU_WIN": {
                    "sku": "SKU_WIN",
                    "productFamily": "Compute Instance",
                    "attributes": {
                        "operatingSystem": "Windows",
                        "tenancy": "Shared"
                    },
                    "description": "Windows t3.medium"
                }
            },
            "terms": {
                "OnDemand": {
                    "SKU_LNX": {
                        "SKU_LNX": {
                            "priceDimensions": {
                                "D1": {
                                    "unit": "Hrs",
                                    "pricePerUnit": { "USD": "0.0416000000" },
                                    "description": "$0.0416 per On Demand Linux t3.medium Instance Hour"
                                }
                            }
                        }
                    },
                    "SKU_WIN": {
                        "SKU_WIN": {
                            "priceDimensions": {
                                "D2": {
                                    "unit": "Hrs",
                                    "pricePerUnit": { "USD": "0.1450000000" }
                                }
                            }
                        }
                    }
                }
            }
        });
        let parsed = parse_offer_rates(&body);
        assert_eq!(
            parsed.publication_date.as_deref(),
            Some("2026-12-01T00:00:00Z")
        );
        let Some(rate) = parsed.rate else {
            return Err("expected linux rate".into());
        };
        assert_eq!(rate.unit, PriceUnit::PerHour);
        assert!((rate.unit_price_usd - 0.0416).abs() < 1e-6);
        assert_eq!(rate.sku_code.as_deref(), Some("SKU_LNX"));
        Ok(())
    }
}
