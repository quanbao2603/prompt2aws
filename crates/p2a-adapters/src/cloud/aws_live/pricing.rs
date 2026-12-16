//! Online AWS Price List API adapter (`us-east-1`, `GetProducts`, `T4.2`).

use p2a_ports::{
    BoxFuture, CancellationCheck, CloudPricingPort, CloudTargetKind, PortError, PriceQuote,
    PriceQuoteRequest,
};
use serde_json::{json, Value};

use super::client::AwsLiveConfig;
use super::transport::{execute_aws_json_post, AwsJsonPostSpec};

/// Online AWS Price List API adapter (`us-east-1`, `GetProducts`, `T4.2`).
#[derive(Debug, Clone)]
pub struct AwsOnlinePricingAdapter {
    config: AwsLiveConfig,
}

impl AwsOnlinePricingAdapter {
    pub fn new(config: AwsLiveConfig) -> Self {
        Self { config }
    }
}

/// Builds an AWS Price List `GetProducts` JSON request payload (`CORE-P0-2`).
pub fn build_get_products_payload(request: &PriceQuoteRequest) -> String {
    let mut filters = vec![json!({
        "Type": "TERM_MATCH",
        "Field": "regionCode",
        "Value": request.region
    })];
    if let Some(hint) = request
        .instance_type_hint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        filters.push(json!({
            "Type": "TERM_MATCH",
            "Field": "instanceType",
            "Value": hint
        }));
    }
    json!({
        "ServiceCode": request.service_code,
        "FormatVersion": "aws_v1",
        "MaxResults": 10,
        "Filters": filters
    })
    .to_string()
}

/// Parses `hourly_usd` from AWS `GetProducts` `PriceList` (supporting both JSON-encoded strings
/// with `terms.OnDemand.*.priceDimensions.*.pricePerUnit.USD` and direct JSON objects).
pub fn parse_get_products_hourly_usd(body: &Value) -> Option<f64> {
    let items = body.get("PriceList").and_then(Value::as_array)?;
    let mut best: Option<((u8, u8, u8, u8), f64)> = None;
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
        if let Some(candidate) = extract_item_hourly_candidate(obj) {
            if best.is_none_or(|(best_score, _)| candidate.0 > best_score) {
                best = Some(candidate);
            }
        }
    }
    best.map(|(_, price)| price)
}

fn extract_item_hourly_candidate(obj: &Value) -> Option<((u8, u8, u8, u8), f64)> {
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

    let offers = obj.pointer("/terms/OnDemand").and_then(Value::as_object)?;
    let mut best: Option<((u8, u8, u8, u8), f64)> = None;
    for offer in offers.values() {
        let Some(dims) = offer.get("priceDimensions").and_then(Value::as_object) else {
            continue;
        };
        for dim in dims.values() {
            let Some(usd) = dim.pointer("/pricePerUnit/USD").and_then(parse_usd_value) else {
                continue;
            };
            let unit = dim.get("unit").and_then(Value::as_str).unwrap_or("");
            let unit_tier = if unit.eq_ignore_ascii_case("Hrs")
                || unit.eq_ignore_ascii_case("Hour")
                || unit.eq_ignore_ascii_case("Hours")
            {
                2
            } else if unit.is_empty() {
                1
            } else {
                0
            };
            let pos_tier = u8::from(usd > 0.0);
            let score = (pos_tier, attr_tier, unit_tier, os_score);
            if best.is_none_or(|(best_score, _)| score > best_score) {
                best = Some((score, usd));
            }
        }
    }
    best
}

fn parse_usd_value(v: &Value) -> Option<f64> {
    let parsed = match v {
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    (parsed.is_finite() && parsed >= 0.0).then_some(parsed)
}

impl CloudPricingPort for AwsOnlinePricingAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::AwsLive
    }

    fn can_price(&self) -> bool {
        true
    }

    fn quote_service<'a>(
        &'a self,
        request: PriceQuoteRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Option<PriceQuote>, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            if request.service_code.trim().is_empty() {
                return Ok(None);
            }
            self.config.validate_endpoint_override()?;
            let (url, host, canonical_uri) = self.config.resolve_target(
                "api.pricing.us-east-1.amazonaws.com",
                "/aws/pricing",
                None,
            )?;
            let creds = self.config.resolve_creds_async().await?;
            let payload = build_get_products_payload(&request);

            let body = execute_aws_json_post(
                &self.config,
                &creds,
                AwsJsonPostSpec {
                    service: "pricing",
                    action: "GetProducts",
                    region: "us-east-1",
                    url,
                    host,
                    canonical_uri,
                    amz_target: "AWSPriceListService.GetProducts",
                    invalid_json_label: "AWS Pricing",
                    payload,
                },
                cancel,
            )
            .await?;

            let Some(hourly_usd) = parse_get_products_hourly_usd(&body) else {
                return Ok(None);
            };
            Ok(Some(PriceQuote {
                service_code: request.service_code,
                region: request.region,
                hourly_usd,
                monthly_usd_est: ((hourly_usd * 730.0) * 100.0).round() / 100.0,
                source: "aws-pricing-api-live".to_string(),
                effective_date: body
                    .get("EffectiveDate")
                    .and_then(Value::as_str)
                    .unwrap_or("live")
                    .to_string(),
            }))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_products_payload_includes_instance_type_filter_and_max_results_ge_5(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let raw = build_get_products_payload(&PriceQuoteRequest {
            region: "us-east-1".to_string(),
            service_code: "AmazonEC2".to_string(),
            instance_type_hint: Some("t3.medium".to_string()),
        });
        let val: Value = serde_json::from_str(&raw)?;
        assert_eq!(val["ServiceCode"], "AmazonEC2");
        assert!(val["MaxResults"].as_u64().unwrap_or(0) >= 5);
        let filters = val["Filters"].as_array().ok_or("missing Filters")?;
        assert_eq!(filters.len(), 2);
        assert_eq!(filters[0]["Field"], "regionCode");
        assert_eq!(filters[0]["Value"], "us-east-1");
        assert_eq!(filters[1]["Field"], "instanceType");
        assert_eq!(filters[1]["Value"], "t3.medium");

        let no_hint_raw = build_get_products_payload(&PriceQuoteRequest {
            region: "eu-west-1".to_string(),
            service_code: "AmazonS3".to_string(),
            instance_type_hint: Some("   ".to_string()),
        });
        let no_hint: Value = serde_json::from_str(&no_hint_raw)?;
        assert_eq!(no_hint["Filters"].as_array().map(Vec::len), Some(1));
        Ok(())
    }

    #[test]
    fn parse_get_products_handles_nested_json_strings_prefers_linux_shared_and_skips_free_tier() {
        let free_tier_sku = json!({
            "product": { "attributes": { "operatingSystem": "Linux", "tenancy": "Shared", "preInstalledSw": "NA", "capacitystatus": "Used" } },
            "terms": { "OnDemand": { "OFFER_FREE": { "priceDimensions": { "DIM_0": { "unit": "Hrs", "pricePerUnit": { "USD": "0.0000000000" } } } } } }
        }).to_string();
        let windows_sku = json!({
            "product": { "attributes": { "operatingSystem": "Windows", "tenancy": "Shared", "preInstalledSw": "NA", "capacitystatus": "Used" } },
            "terms": { "OnDemand": { "OFFER_WIN": { "priceDimensions": { "DIM_WIN": { "unit": "Hrs", "pricePerUnit": { "USD": "0.0832000000" } } } } } }
        }).to_string();
        let linux_sku = json!({
            "product": { "attributes": { "operatingSystem": "Linux", "tenancy": "Shared", "preInstalledSw": "NA", "capacitystatus": "Used" } },
            "terms": { "OnDemand": { "OFFER_LNX": { "priceDimensions": { "DIM_LNX": { "unit": "Hrs", "pricePerUnit": { "USD": "0.0416000000" } } } } } }
        }).to_string();

        let body = json!({ "PriceList": [free_tier_sku, windows_sku, linux_sku] });
        let hourly = parse_get_products_hourly_usd(&body).unwrap_or_else(|| unreachable!());
        assert!((hourly - 0.0416).abs() < 1e-6);

        let mock_hourly_sku = json!({
            "product": { "attributes": { "operatingSystem": "Linux", "tenancy": "Shared", "preInstalledSw": "NA", "capacitystatus": "Used" } },
            "terms": { "OnDemand": { "OFFER": { "priceDimensions": { "DIM": { "unit": "Hrs", "pricePerUnit": { "USD": "0.05" } } } } } }
        });
        assert_eq!(
            parse_get_products_hourly_usd(&json!({ "PriceList": [mock_hourly_sku] })),
            Some(0.05)
        );
        // Synthetic non-AWS `hourly_usd` shortcut must NOT be accepted in production parser.
        let legacy_shortcut = json!({ "PriceList": [{ "hourly_usd": 0.05 }] });
        assert_eq!(parse_get_products_hourly_usd(&legacy_shortcut), None);

        let empty = json!({ "PriceList": [] });
        assert_eq!(parse_get_products_hourly_usd(&empty), None);
    }
}
