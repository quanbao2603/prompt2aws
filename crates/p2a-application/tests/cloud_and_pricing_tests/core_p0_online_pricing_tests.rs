//! Contract tests for `CORE-P0-2` online pricing service slug mapping and caching.

use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_application::estimate_online_cost;
use p2a_ports::{
    BoxFuture, CancellationCheck, CloudPricingPort, CloudTargetKind, NeverCancelled, PortError,
    PriceQuote, PriceQuoteRequest,
};
use p2a_schema::parse_yaml;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn block_on_ready<F: std::future::Future>(fut: F) -> Result<F::Output, Box<dyn std::error::Error>> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = std::pin::pin!(fut);
    match pinned.as_mut().poll(&mut cx) {
        Poll::Ready(out) => Ok(out),
        Poll::Pending => Err("unexpected Pending in synchronous test future".into()),
    }
}

struct RecordingPricingPort {
    seen: Arc<Mutex<Vec<PriceQuoteRequest>>>,
}

impl CloudPricingPort for RecordingPricingPort {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::AwsLive
    }
    fn can_price(&self) -> bool {
        true
    }
    fn quote_service<'a>(
        &'a self,
        request: PriceQuoteRequest,
        _cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Option<PriceQuote>, PortError>> {
        Box::pin(async move {
            let code = request.service_code.clone();
            let region = request.region.clone();
            if let Ok(mut g) = self.seen.lock() {
                g.push(request);
            }
            if code == "AmazonEC2" {
                return Ok(Some(PriceQuote {
                    service_code: code,
                    region,
                    hourly_usd: 0.0416,
                    monthly_usd_est: 30.37,
                    source: "aws-pricing-api-live".to_string(),
                    effective_date: "2026-12-01".to_string(),
                    unit: p2a_ports::PriceUnit::PerHour,
                    unit_price_usd: 0.0416,
                    ..Default::default()
                }));
            }
            Ok(None)
        })
    }
}

#[test]
fn online_pricing_maps_catalog_slugs_to_pascal_case_and_falls_back_cleanly() -> TestResult {
    let doc = parse_yaml(
        r#"
schema_version: 1
meta: { id: "online_map_test", title: "Online Map" }
pages:
  - id: "p1"
    name: "Main"
    topology:
      nodes:
        - id: "ec2_1"
          kind: "service"
          label: "App"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:amazon-ec2", kind: "service", slug: "amazon-ec2", asset: "a.svg" }
          pricing: { sku: "t3.medium", quantity: 2 }
        - id: "s3_1"
          kind: "service"
          label: "Bucket"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:amazon-simple-storage-service", kind: "service", slug: "amazon-simple-storage-service", asset: "s3.svg" }
        - id: "unmapped_1"
          kind: "service"
          label: "Custom"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:custom:foo", kind: "service", slug: "custom-widget", asset: "b.svg" }
"#,
    )?;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let port = RecordingPricingPort {
        seen: Arc::clone(&seen),
    };
    let outcome = block_on_ready(estimate_online_cost(
        &doc,
        Some("us-east-1"),
        &port,
        &NeverCancelled,
    ))??;
    let calls = seen.lock().map_err(|_| "mutex poisoned")?;
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].service_code, "AmazonEC2");
    assert_eq!(calls[0].instance_type_hint.as_deref(), Some("t3.medium"));
    assert_eq!(calls[1].service_code, "AmazonS3");
    assert_eq!(outcome.live_quoted_nodes, vec!["ec2_1".to_string()]);
    assert_eq!(outcome.fallback_nodes, vec!["s3_1".to_string()]);
    assert_eq!(
        outcome.report.unpriced_node_ids,
        vec!["unmapped_1".to_string()]
    );
    Ok(())
}
