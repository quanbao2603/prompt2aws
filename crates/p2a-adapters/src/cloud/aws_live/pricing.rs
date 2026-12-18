//! Online AWS Price List API adapter (`us-east-1`, `GetProducts`, `T4.2`, Wave P2).

mod parser;
mod specs;

pub use parser::{
    build_price_quote, parse_get_products_candidate, parse_get_products_hourly_usd,
    ParsedQuoteCandidate,
};
pub use specs::{
    build_get_products_payload, build_get_products_payload_with_token, ServicePricingQuerySpec,
    ALL_SPECS, MAX_GET_PRODUCTS_PAGES, MAX_GET_PRODUCTS_RESULTS,
};

use p2a_ports::{
    BoxFuture, CancellationCheck, CloudPricingPort, CloudTargetKind, PortError, PriceQuote,
    PriceQuoteRequest,
};
use serde_json::Value;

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

            let mut next_token: Option<String> = None;
            let mut last_effective_date = "live".to_string();

            for page in 0..MAX_GET_PRODUCTS_PAGES {
                if cancel.is_cancelled() {
                    return Err(PortError::cancelled());
                }
                let payload =
                    build_get_products_payload_with_token(&request, next_token.as_deref());
                let body = execute_aws_json_post(
                    &self.config,
                    &creds,
                    AwsJsonPostSpec {
                        service: "pricing",
                        action: "GetProducts",
                        region: "us-east-1",
                        url: url.clone(),
                        host: host.clone(),
                        canonical_uri: canonical_uri.clone(),
                        amz_target: "AWSPriceListService.GetProducts",
                        invalid_json_label: "AWS Pricing",
                        payload,
                    },
                    cancel,
                )
                .await?;

                if let Some(eff) = body
                    .get("EffectiveDate")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    last_effective_date = eff.to_string();
                }

                if let Some(candidate) = parse_get_products_candidate(&body) {
                    if candidate.unit == p2a_ports::PriceUnit::Free
                        || candidate.unit_price_usd > 0.0
                    {
                        let eff = body
                            .get("EffectiveDate")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| last_effective_date.clone());
                        return Ok(Some(build_price_quote(
                            request.service_code,
                            request.region,
                            candidate,
                            eff,
                        )));
                    }
                }

                let tok = body
                    .get("NextToken")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                if tok.is_none() || page + 1 >= MAX_GET_PRODUCTS_PAGES {
                    break;
                }
                next_token = tok;
            }

            Ok(None)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_products_payload_includes_canonical_service_filters_and_max_results_100(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let raw = build_get_products_payload(&PriceQuoteRequest {
            region: "us-east-1".to_string(),
            service_code: "AmazonEC2".to_string(),
            instance_type_hint: Some("t3.medium".to_string()),
            ..Default::default()
        });
        let val: Value = serde_json::from_str(&raw)?;
        assert_eq!(val["ServiceCode"], "AmazonEC2");
        assert_eq!(val["MaxResults"], 100);
        let filters = val["Filters"].as_array().ok_or("missing Filters")?;
        assert!(filters
            .iter()
            .any(|f| f["Field"] == "regionCode" && f["Value"] == "us-east-1"));
        assert!(filters
            .iter()
            .any(|f| f["Field"] == "operatingSystem" && f["Value"] == "Linux"));
        assert!(filters
            .iter()
            .any(|f| f["Field"] == "tenancy" && f["Value"] == "Shared"));
        assert!(filters
            .iter()
            .any(|f| f["Field"] == "instanceType" && f["Value"] == "t3.medium"));

        let rds_multi = build_get_products_payload(&PriceQuoteRequest {
            region: "ap-southeast-1".to_string(),
            service_code: "AmazonRDS".to_string(),
            instance_type_hint: Some("db.t4g.medium".to_string()),
            multi_az: Some(true),
            database_engine: Some("PostgreSQL".to_string()),
            ..Default::default()
        });
        let rds_val: Value = serde_json::from_str(&rds_multi)?;
        let rds_filters = rds_val["Filters"].as_array().ok_or("missing RDS filters")?;
        assert!(rds_filters
            .iter()
            .any(|f| f["Field"] == "deploymentOption" && f["Value"] == "Multi-AZ"));
        assert!(rds_filters
            .iter()
            .any(|f| f["Field"] == "databaseEngine" && f["Value"] == "PostgreSQL"));

        let s3_raw = build_get_products_payload(&PriceQuoteRequest {
            region: "eu-west-1".to_string(),
            service_code: "AmazonS3".to_string(),
            ..Default::default()
        });
        let s3_val: Value = serde_json::from_str(&s3_raw)?;
        let s3_filters = s3_val["Filters"].as_array().ok_or("missing S3 filters")?;
        assert!(s3_filters
            .iter()
            .any(|f| f["Field"] == "storageClass" && f["Value"] == "General Purpose"));
        Ok(())
    }
}
