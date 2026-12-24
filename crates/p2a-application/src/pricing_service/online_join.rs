//! Pure-Rust bounded join combinator, filter hash, and catalog slug mapping for online pricing (Wave P2).
//!
//! Zero OS, network, clock, or Tokio dependencies so `p2a-application` stays pure core (`Gate 1`).

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use p2a_ports::{
    BoxFuture, CancellationCheck, ClockPort, CloudPricingPort, PortError, PriceQuote,
    PriceQuoteRequest, PricingQuoteCachePort,
};
use sha2::{Digest, Sha256};

use crate::ApplicationError;

/// Optional persistent quote cache + pure clock context for live pricing (`Wave P2`).
#[derive(Clone, Copy, Default)]
pub struct OnlineQuoteContext<'a> {
    pub cache: Option<&'a dyn PricingQuoteCachePort>,
    pub clock: Option<&'a dyn ClockPort>,
    pub bulk_snapshot: Option<&'a p2a_ports::BulkPricingSnapshotData>,
}

impl std::fmt::Debug for OnlineQuoteContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OnlineQuoteContext")
            .field("has_cache", &self.cache.is_some())
            .field("has_clock", &self.clock.is_some())
            .field("has_bulk_snapshot", &self.bulk_snapshot.is_some())
            .finish()
    }
}

pub(super) const MAX_CONCURRENT_QUOTES: usize = 4;

const QUOTE_CACHE_TTL_SECS: u64 = 86_400;

pub(super) struct QuoteTask {
    pub cache_key: String,
    pub request: PriceQuoteRequest,
}

pub(super) async fn resolve_cached_or_fetch_quotes(
    task_order: Vec<String>,
    mut unique_tasks: BTreeMap<String, QuoteTask>,
    force_refresh: bool,
    pricing_port: &dyn CloudPricingPort,
    ctx: &OnlineQuoteContext<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<BTreeMap<String, Option<PriceQuote>>, ApplicationError> {
    let mut quote_cache: BTreeMap<String, Option<PriceQuote>> = BTreeMap::new();
    let now_epoch = ctx.clock.map(ClockPort::now_unix_secs);
    let mut to_fetch: Vec<QuoteTask> = Vec::new();
    for key in task_order {
        let Some(task) = unique_tasks.remove(&key) else {
            continue;
        };
        let mut cached = None;
        if !force_refresh {
            if let (Some(store), Some(now)) = (ctx.cache, now_epoch) {
                cached = store
                    .get_cached_quote(
                        &task.request.service_code,
                        &task.request.region,
                        &task.cache_key,
                        now,
                    )
                    .map_err(ApplicationError::Port)?;
            }
        }
        if cached.is_some() {
            quote_cache.insert(task.cache_key.clone(), cached);
        } else {
            to_fetch.push(task);
        }
    }

    let fetched = fetch_quotes_bounded(to_fetch, pricing_port, cancel).await?;
    for (cache_key, request, result) in fetched {
        if let Some(ref q) = result {
            if let (Some(store), Some(now)) = (ctx.cache, now_epoch) {
                store
                    .put_cached_quote(
                        &request.service_code,
                        &request.region,
                        &cache_key,
                        q,
                        now,
                        QUOTE_CACHE_TTL_SECS,
                    )
                    .map_err(ApplicationError::Port)?;
            }
        }
        quote_cache.insert(cache_key, result);
    }
    Ok(quote_cache)
}

/// Pure-Rust bounded concurrency (`<= 4`) fan-out over `CloudPricingPort::quote_service`
/// with zero Tokio dependency so `p2a-application` stays pure core (`Gate 1`).
pub(super) async fn fetch_quotes_bounded(
    tasks: Vec<QuoteTask>,
    pricing_port: &dyn CloudPricingPort,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<(String, PriceQuoteRequest, Option<PriceQuote>)>, ApplicationError> {
    let mut results = Vec::with_capacity(tasks.len());
    let mut iter = tasks.into_iter();
    loop {
        let mut chunk = Vec::with_capacity(MAX_CONCURRENT_QUOTES);
        for _ in 0..MAX_CONCURRENT_QUOTES {
            if let Some(t) = iter.next() {
                chunk.push(t);
            } else {
                break;
            }
        }
        if chunk.is_empty() {
            break;
        }
        if cancel.is_cancelled() {
            return Err(ApplicationError::Port(PortError::cancelled()));
        }
        type QuoteFetchFuture<'a> = BoxFuture<
            'a,
            Result<(String, PriceQuoteRequest, Option<PriceQuote>), ApplicationError>,
        >;
        let mut boxes: Vec<QuoteFetchFuture<'_>> = Vec::with_capacity(chunk.len());
        for task in chunk {
            let req = task.request.clone();
            let cache_key = task.cache_key;
            boxes.push(Box::pin(async move {
                let res = pricing_port.quote_service(task.request, cancel).await;
                res.map(|quote| (cache_key, req, quote))
                    .map_err(ApplicationError::Port)
            }));
        }
        let chunk_out = join_all_bounded(boxes).await?;
        results.extend(chunk_out);
    }
    Ok(results)
}

/// Minimal pure `std::future::Future` join combinator (zero external runtime dependencies).
fn join_all_bounded<F, T, E>(mut futures: Vec<F>) -> impl Future<Output = Result<Vec<T>, E>>
where
    F: Future<Output = Result<T, E>> + Unpin,
{
    struct JoinState<F, T, E> {
        futures: Vec<Option<Pin<Box<F>>>>,
        ready: Vec<Option<T>>,
        remaining: usize,
        _marker: std::marker::PhantomData<fn() -> E>,
    }
    let mut ready = Vec::with_capacity(futures.len());
    let mut boxed = Vec::with_capacity(futures.len());
    for f in futures.drain(..) {
        ready.push(None);
        boxed.push(Some(Box::pin(f) as Pin<Box<F>>));
    }
    let remaining = boxed.len();
    let mut state: JoinState<F, T, E> = JoinState {
        futures: boxed,
        ready,
        remaining,
        _marker: std::marker::PhantomData,
    };
    std::future::poll_fn(move |cx: &mut Context<'_>| {
        for idx in 0..state.futures.len() {
            let Some(mut fut) = state.futures[idx].take() else {
                continue;
            };
            match fut.as_mut().poll(cx) {
                Poll::Ready(Ok(val)) => {
                    state.ready[idx] = Some(val);
                    state.remaining -= 1;
                }
                Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
                Poll::Pending => {
                    state.futures[idx] = Some(fut);
                }
            }
        }
        if state.remaining == 0 {
            let mut out = Vec::with_capacity(state.ready.len());
            for v in state.ready.drain(..).flatten() {
                out.push(v);
            }
            Poll::Ready(Ok(out))
        } else {
            Poll::Pending
        }
    })
}

/// Computes a deterministic SHA-256 filter hash for SQLite quote cache keying (`Wave P2`).
pub fn build_filter_hash(
    service_code: &str,
    region: &str,
    instance_hint: Option<&str>,
    multi_az: bool,
    database_engine: Option<&str>,
    storage_class: Option<&str>,
) -> String {
    let mut h = Sha256::new();
    h.update(service_code.as_bytes());
    h.update(b"|");
    h.update(region.as_bytes());
    h.update(b"|");
    h.update(instance_hint.unwrap_or("").as_bytes());
    h.update(b"|");
    h.update(if multi_az { b"ma:1" } else { b"ma:0" });
    h.update(b"|");
    h.update(database_engine.unwrap_or("").as_bytes());
    h.update(b"|");
    h.update(storage_class.unwrap_or("").as_bytes());
    format!("sha256:{}", hex::encode(h.finalize()))
}

/// Maps a `p2a-catalog` kebab-case slug (or short alias / canonical PascalCase code) to the
/// official AWS Price List API `ServiceCode` (`CORE-P0-2`, unified SSOT `S3-4`).
pub fn catalog_slug_to_aws_service_code(slug: &str) -> Option<&'static str> {
    super::rates::lookup_aws_service_code(slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_slug_maps_to_canonical_aws_service_codes() {
        for (slug, expected) in [
            ("amazon-ec2", "AmazonEC2"),
            ("amazon-simple-storage-service", "AmazonS3"),
            ("amazon-rds", "AmazonRDS"),
            ("aws-lambda", "AWSLambda"),
            ("amazon-dynamodb", "AmazonDynamoDB"),
            ("amazon-elastic-container-service", "AmazonECS"),
            ("amazon-elastic-kubernetes-service", "AmazonEKS"),
            ("amazon-elasticache", "AmazonElastiCache"),
            ("amazon-api-gateway", "AmazonApiGateway"),
            ("amazon-cloudfront", "AmazonCloudFront"),
            ("amazon-simple-queue-service", "AWSQueueService"),
            ("amazon-simple-notification-service", "AmazonSNS"),
            ("amazon-eventbridge", "AWSEvents"),
            ("amazon-virtual-private-cloud", "AmazonVPC"),
            ("amazon-bedrock", "AmazonBedrock"),
            ("service:compute:aws-lambda", "AWSLambda"),
        ] {
            assert_eq!(
                catalog_slug_to_aws_service_code(slug),
                Some(expected),
                "slug '{slug}'"
            );
        }
        assert_eq!(
            catalog_slug_to_aws_service_code("custom-unknown-widget"),
            None
        );
    }

    #[test]
    fn filter_hash_is_deterministic_and_sensitive_to_flags() {
        let a = build_filter_hash(
            "AmazonRDS",
            "us-east-1",
            Some("db.t3.medium"),
            true,
            Some("PostgreSQL"),
            None,
        );
        let b = build_filter_hash(
            "AmazonRDS",
            "us-east-1",
            Some("db.t3.88"),
            true,
            Some("PostgreSQL"),
            None,
        );
        let c = build_filter_hash(
            "AmazonRDS",
            "us-east-1",
            Some("db.t3.medium"),
            false,
            Some("PostgreSQL"),
            None,
        );
        assert!(a.starts_with("sha256:"));
        assert_ne!(a, b);
        assert_ne!(a, c);
    }
}
