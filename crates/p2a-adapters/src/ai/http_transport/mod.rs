//! Shared AI HTTP client limits, DNS-aware SSRF validation, bounded streaming body reader,
//! non-blocking secret lookup, overall-deadline enforcement, and observer-wired retry execution.

mod client_builder;
mod retry_policy;
mod streaming;

use std::sync::Arc;
use std::time::Duration;

use p2a_ports::{
    AiRetryObserver, CancellationCheck, PortError, SecretKey, SecretStore, SecretString,
};
use p2a_security::OutboundNetPolicy;
use reqwest::header::HeaderMap;
use reqwest::Method;

pub use crate::ai::retry_policy::{
    classify_http_status, DEFAULT_MAX_RETRIES, DEFAULT_RETRY_BASE_DELAY_MS, MAX_RETRY_AFTER_SECS,
};
pub use client_builder::{
    build_http_client, build_pinned_http_client_for_endpoint, validate_and_build_pinned_client,
    validate_and_get_pooled_client, validate_url_with_dns_async, PinnedDnsResolver,
    ValidatedDnsResolver,
};
pub(crate) use retry_policy::read_bounded_response_bytes;
#[cfg(any(feature = "bedrock", feature = "aws-live"))]
pub(crate) use retry_policy::{send_with_cancel, SendOutcome};
#[cfg(feature = "bedrock")]
pub(crate) use streaming::read_streaming_binary_chunks;
pub(crate) use streaming::{post_json_streaming_lines, with_sse_accept_header};

pub const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 15;
pub const DEFAULT_TOTAL_TIMEOUT_SECS: u64 = 180;
pub const DEFAULT_OVERALL_DEADLINE_SECS: u64 = 345;
pub const MAX_PROVIDER_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct AiHttpConfig {
    pub connect_timeout: Duration,
    pub total_timeout: Duration,
    pub overall_deadline: Duration,
    pub max_retries: u8,
    pub max_response_bytes: usize,
    pub retry_base_delay: Duration,
}

impl Default for AiHttpConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS),
            total_timeout: Duration::from_secs(DEFAULT_TOTAL_TIMEOUT_SECS),
            overall_deadline: Duration::from_secs(DEFAULT_OVERALL_DEADLINE_SECS),
            max_retries: DEFAULT_MAX_RETRIES,
            max_response_bytes: MAX_PROVIDER_RESPONSE_BYTES,
            retry_base_delay: Duration::from_millis(DEFAULT_RETRY_BASE_DELAY_MS),
        }
    }
}

/// Cohesive request parameters for [`post_json_bounded`] and [`post_json_bounded_with_observer`].
pub struct BoundedJsonPost<'a> {
    pub provider_id: &'a str,
    pub client: &'a reqwest::Client,
    pub policy: &'a OutboundNetPolicy,
    pub cfg: &'a AiHttpConfig,
    pub url: &'a str,
    pub headers: HeaderMap,
    pub body: &'a serde_json::Value,
}

impl std::fmt::Debug for BoundedJsonPost<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoundedJsonPost")
            .field("provider_id", &self.provider_id)
            .field("url", &self.url)
            .field("header_count", &self.headers.len())
            .finish()
    }
}

pub(super) struct BoundedHttpRequest<'a> {
    pub provider_id: &'a str,
    pub policy: &'a OutboundNetPolicy,
    pub cfg: &'a AiHttpConfig,
    pub method: Method,
    pub url: &'a str,
    pub headers: HeaderMap,
    pub json_body: Option<&'a serde_json::Value>,
    pub max_attempts: u8,
}

/// Loads a BYOK secret from a potentially blocking `SecretStore` on Tokio's blocking pool.
pub async fn get_secret_nonblocking(
    secret_store: &Arc<dyn SecretStore>,
    key: SecretKey,
) -> Result<Option<SecretString>, PortError> {
    let store = Arc::clone(secret_store);
    tokio::task::spawn_blocking(move || store.get_secret(&key))
        .await
        .map_err(|e| {
            client_builder::internal_err(format!("blocking secret lookup task failed: {e}"))
        })?
}

/// Executes a bounded JSON POST request with an optional retry telemetry observer.
pub async fn post_json_bounded_with_observer(
    req: BoundedJsonPost<'_>,
    cancel: &dyn CancellationCheck,
    observer: Option<&dyn AiRetryObserver>,
) -> Result<String, PortError> {
    let _ = req.client;
    let max_attempts = req.cfg.max_retries.saturating_add(1).min(5);
    retry_policy::execute_bounded_request(
        BoundedHttpRequest {
            provider_id: req.provider_id,
            policy: req.policy,
            cfg: req.cfg,
            method: Method::POST,
            url: req.url,
            headers: req.headers,
            json_body: Some(req.body),
            max_attempts,
        },
        cancel,
        observer,
    )
    .await
}

/// Executes a bounded JSON POST request enforcing SSRF allowlist, redirects disabled, cancellation,
/// streaming size ceiling (`max_response_bytes`), overall deadline, and bounded retry.
pub async fn post_json_bounded(
    req: BoundedJsonPost<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<String, PortError> {
    post_json_bounded_with_observer(req, cancel, None).await
}

/// Executes a bounded HTTP GET enforcing SSRF allowlist, redirects disabled, cancellation, and byte cap.
pub async fn get_bounded(
    provider_id: &str,
    client: &reqwest::Client,
    policy: &OutboundNetPolicy,
    cfg: &AiHttpConfig,
    url: &str,
    headers: HeaderMap,
    cancel: &dyn CancellationCheck,
) -> Result<String, PortError> {
    let _ = client;
    retry_policy::execute_bounded_request(
        BoundedHttpRequest {
            provider_id,
            policy,
            cfg,
            method: Method::GET,
            url,
            headers,
            json_body: None,
            max_attempts: 1,
        },
        cancel,
        None,
    )
    .await
}

#[cfg(test)]
#[path = "../http_transport_test.rs"]
mod tests;
