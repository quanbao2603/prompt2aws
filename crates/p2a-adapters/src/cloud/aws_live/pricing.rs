//! Online AWS Price List API adapter (`us-east-1`, `GetProducts`, `T4.2`).

use p2a_ports::{
    BoxFuture, CancellationCheck, CloudPricingPort, CloudTargetKind, PortError, PriceQuote,
    PriceQuoteRequest,
};
use serde_json::{json, Value};

use super::client::{build_aws_http_client, unwrap_pooled_client, AwsLiveConfig};
use super::transport::{execute_aws_json_post, AwsJsonPostSpec};

/// Online AWS Price List API adapter (`us-east-1`, `GetProducts`, `T4.2`).
#[derive(Debug, Clone)]
pub struct AwsOnlinePricingAdapter {
    config: AwsLiveConfig,
    client: Result<reqwest::Client, String>,
}

impl AwsOnlinePricingAdapter {
    pub fn new(config: AwsLiveConfig) -> Self {
        Self {
            config,
            client: build_aws_http_client(),
        }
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
            self.config.validate_endpoint_override()?;
            let _ = self.config.resolve_target(
                "api.pricing.us-east-1.amazonaws.com",
                "/aws/pricing",
                None,
            )?;
            let creds = self.config.resolve_creds_async().await?;
            let client = unwrap_pooled_client(&self.client)?;
            let payload = json!({
                "ServiceCode": request.service_code,
                "FormatVersion": "aws_v1",
                "MaxResults": 1,
                "Filters": [
                    { "Type": "TERM_MATCH", "Field": "regionCode", "Value": request.region }
                ]
            })
            .to_string();

            let body = execute_aws_json_post(
                &self.config,
                client,
                &creds,
                AwsJsonPostSpec {
                    service: "pricing",
                    action: "GetProducts",
                    region: "us-east-1",
                    default_host: "api.pricing.us-east-1.amazonaws.com",
                    override_path: "/aws/pricing",
                    amz_target: "AWSPriceListService.GetProducts",
                    invalid_json_label: "AWS Pricing",
                    payload,
                },
                cancel,
            )
            .await?;

            let hourly = body
                .get("PriceList")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(|item| item.get("hourly_usd").and_then(Value::as_f64));
            let Some(hourly_usd) = hourly else {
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
