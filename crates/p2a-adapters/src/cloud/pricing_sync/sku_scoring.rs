//! Service-family ranking and canonical SKU scoring for AWS Price List rows.

use p2a_ports::{BulkSkuRate, PriceUnit};

use super::csv_parser::{val, CsvColMap};

pub type CsvScore = (u8, u8, u8, u8, u8);

pub fn is_first_tier_range(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty() || trimmed == "0" || trimmed.parse::<f64>().is_ok_and(|value| value == 0.0)
}

pub fn service_family_rank(
    service: &str,
    family: &str,
    storage: &str,
    usage: &str,
    description: &str,
    unit: PriceUnit,
    first_tier: bool,
) -> u8 {
    let service = service.trim().to_ascii_lowercase();
    let family = family.trim().to_ascii_lowercase();
    let storage = storage.trim().to_ascii_lowercase();
    let description = description.to_ascii_lowercase();
    match service.as_str() {
        "amazonec2" => {
            if family.contains("data transfer") || family.contains("storage") {
                0
            } else {
                u8::from(family == "compute instance") * 4
                    + u8::from(unit == PriceUnit::PerHour) * 2
                    + u8::from(usage.contains("boxusage") && !usage.contains("host")) * 2
            }
        }
        "amazons3" => {
            if family.contains("data transfer")
                || family.contains("fee")
                || family.contains("request")
            {
                0
            } else {
                u8::from(family == "storage") * 4
                    + u8::from(storage == "general purpose" || storage == "standard") * 3
                    + u8::from(unit == PriceUnit::PerGbMonth) * 2
                    + u8::from(usage.contains("timedstorage-bytehrs")) * 2
                    + u8::from(first_tier)
            }
        }
        "amazonrds" => {
            u8::from(family == "database instance") * 4
                + u8::from(unit == PriceUnit::PerHour) * 2
                + u8::from(usage.contains("instanceusage")) * 2
        }
        "amazonelasticache" => {
            u8::from(family.contains("cache")) * 4 + u8::from(unit == PriceUnit::PerHour) * 2
        }
        "amazonvpc" => {
            u8::from(family == "nat gateway") * 4
                + u8::from(unit == PriceUnit::PerHour) * 2
                + u8::from(usage.contains("natgateway-hours")) * 2
        }
        "awselb" => {
            if family.contains("data transfer") || description.contains("trust store") {
                0
            } else {
                u8::from(family.contains("load balancer")) * 3
                    + u8::from(family.contains("application"))
                    + u8::from(unit == PriceUnit::PerHour) * 2
                    + u8::from(usage.contains("loadbalancerusage")) * 2
            }
        }
        "amazoneks" => {
            u8::from(unit == PriceUnit::PerHour) * 3
                + u8::from(usage.contains("cluster") || description.contains("cluster")) * 3
        }
        "amazonecs" => {
            u8::from(family.contains("compute")) * 3
                + u8::from(unit == PriceUnit::PerHour) * 2
                + u8::from(usage.contains("fargate")) * 2
        }
        "awslambda" => {
            u8::from(family == "serverless") * 3
                + u8::from(unit == PriceUnit::PerMillionRequests || usage.contains("request")) * 2
                + u8::from(first_tier)
        }
        "amazondynamodb" => {
            if family.contains("data transfer") {
                0
            } else {
                u8::from(matches!(
                    unit,
                    PriceUnit::PerGbMonth | PriceUnit::PerMillionRequests
                )) * 3
                    + u8::from(first_tier)
            }
        }
        "amazoncloudfront" => {
            if description.contains("origin") {
                0
            } else {
                u8::from(family == "data transfer") * 3
                    + u8::from(unit == PriceUnit::PerGb) * 2
                    + u8::from(usage.starts_with("us-datatransfer-out")) * 3
                    + u8::from(usage.starts_with("eu-datatransfer-out")) * 2
                    + u8::from(first_tier)
            }
        }
        "amazonapigateway" => {
            u8::from(family == "api calls") * 3
                + u8::from(unit == PriceUnit::PerMillionRequests) * 2
                + u8::from(first_tier)
        }
        "amazonbedrock" => u8::from(unit == PriceUnit::Per1kTokens) * 3 + u8::from(first_tier),
        "awsqueueservice" => {
            if family.contains("data transfer") {
                0
            } else {
                u8::from(family.contains("queue") || family.contains("api request")) * 3
                    + u8::from(unit == PriceUnit::PerMillionRequests) * 3
                    + u8::from(usage.contains("requests-tier1") || description.contains("standard"))
                        * 2
                    + u8::from(first_tier)
            }
        }
        _ => {
            if family.contains("data transfer") {
                0
            } else {
                2 + u8::from(storage == "general purpose" || storage == "standard") * 2
                    + u8::from(first_tier)
            }
        }
    }
}

pub fn parse_scored_rate_row(
    service: &str,
    cols: &CsvColMap,
    values: &[String],
) -> Option<(CsvScore, BulkSkuRate)> {
    let sku = values.get(cols.sku)?.trim();
    if sku.is_empty() || !val(values, Some(cols.term)).eq_ignore_ascii_case("ondemand") {
        return None;
    }
    let currency = val(values, cols.currency).trim();
    if !currency.is_empty() && !currency.eq_ignore_ascii_case("usd") {
        return None;
    }
    let allowed = [
        (cols.os, &["Linux", "NA"][..]),
        (cols.tenancy, &["Shared", "NA"][..]),
        (cols.pre_sw, &["NA"][..]),
        (cols.capacity, &["Used", "NA"][..]),
        (cols.deployment, &["Single-AZ", "NA"][..]),
    ];
    if allowed.iter().any(|(i, a)| {
        let x = val(values, *i).trim();
        !x.is_empty() && !a.iter().any(|y| x.eq_ignore_ascii_case(y))
    }) {
        return None;
    }
    let usage = val(values, cols.usage).to_ascii_lowercase();
    if [
        "spot",
        "reserved",
        "unused",
        "outpost",
        "wavelength",
        "localzone",
    ]
    .iter()
    .any(|excluded| usage.contains(excluded))
    {
        return None;
    }
    let storage = val(values, cols.storage);
    let engine = val(values, cols.engine);
    let engine_rank: u8 = if engine.is_empty()
        || ["postgresql", "mysql", "redis", "valkey", "na"]
            .iter()
            .any(|e| engine.eq_ignore_ascii_case(e))
    {
        2
    } else {
        1
    };
    let unit_raw = val(values, Some(cols.unit));
    let unit = PriceUnit::from_raw_unit(unit_raw)?;
    let usd = val(values, Some(cols.price)).trim().parse::<f64>().ok()?;
    if !usd.is_finite() || usd < 0.0 {
        return None;
    }
    let (price, unit_rank) = super::parser::normalize_unit_price(usd, unit, unit_raw);
    let description = {
        let d = val(values, cols.description).trim();
        if d.is_empty() {
            val(values, cols.family).to_string()
        } else {
            d.to_string()
        }
    };
    let family_rank = service_family_rank(
        service,
        val(values, cols.family),
        storage,
        &usage,
        &description,
        unit,
        is_first_tier_range(val(values, cols.starting_range)),
    );
    let score = (
        u8::from(price > 0.0),
        family_rank,
        super::parser::instance_type_score(Some(val(values, cols.instance))),
        engine_rank.saturating_mul(4) + unit_rank,
        super::parser::score_desc(&description).saturating_mul(2)
            + u8::from(is_first_tier_range(val(values, cols.starting_range))),
    );
    let rate = BulkSkuRate {
        unit,
        unit_price_usd: price,
        sku_code: Some(sku.to_string()),
        description,
    };
    Some((score, rate))
}
