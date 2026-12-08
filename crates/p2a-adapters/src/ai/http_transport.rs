//! Shared AI HTTP client limits, DNS-aware SSRF validation, bounded streaming body reader,
//! non-blocking secret lookup, overall-deadline enforcement, and observer-wired retry execution.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_ports::{
    port_error_codes, AiRetryObserver, CancellationCheck, PortError, PortErrorCategory, SecretKey,
    SecretStore, SecretString,
};
use p2a_security::{OutboundNetPolicy, Redactor, ValidatedEndpoint};
use reqwest::header::HeaderMap;
use reqwest::Method;

use crate::ai::retry_policy::{
    build_retry_attempt_event, classify_transport_error, compute_retry_delay,
    format_retry_exhausted_error, parse_retry_after_secs, sleep_with_cancellation,
};
pub use crate::ai::retry_policy::{
    classify_http_status, DEFAULT_MAX_RETRIES, DEFAULT_RETRY_BASE_DELAY_MS, MAX_RETRY_AFTER_SECS,
};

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

struct BoundedHttpRequest<'a> {
    provider_id: &'a str,
    policy: &'a OutboundNetPolicy,
    cfg: &'a AiHttpConfig,
    method: Method,
    url: &'a str,
    headers: HeaderMap,
    json_body: Option<&'a serde_json::Value>,
    max_attempts: u8,
}

/// Connection-bound DNS resolver for `reqwest::Client` pinning every TCP dial strictly
/// to the pre-validated `SocketAddr` list from [`ValidatedEndpoint`] (`F-R17-04`).
#[derive(Debug, Clone)]
pub struct PinnedDnsResolver {
    expected_host: String,
    pinned_addrs: Vec<SocketAddr>,
}

impl PinnedDnsResolver {
    pub fn new(endpoint: &ValidatedEndpoint) -> Result<Self, PortError> {
        let expected_host = endpoint.host.trim().to_ascii_lowercase();
        let pinned_addrs = endpoint.socket_addrs();
        if expected_host.is_empty() || pinned_addrs.is_empty() {
            return Err(PortError::policy_denied(format!(
                "SSRF pinned DNS resolver refused empty host or addresses for '{}'",
                endpoint.url
            )));
        }
        Ok(Self {
            expected_host,
            pinned_addrs,
        })
    }

    pub fn expected_host(&self) -> &str {
        &self.expected_host
    }

    pub fn pinned_addrs(&self) -> &[SocketAddr] {
        &self.pinned_addrs
    }
}

impl reqwest::dns::Resolve for PinnedDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let requested = name.as_str().trim().to_ascii_lowercase();
        let requested_norm = requested
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(&requested);
        if requested_norm != self.expected_host || self.pinned_addrs.is_empty() {
            let expected = self.expected_host.clone();
            return Box::pin(std::future::ready(Err(Box::new(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "SSRF pinned DNS resolver rejected host '{requested_norm}' (expected '{expected}')"
                ),
            ))
                as Box<dyn std::error::Error + Send + Sync>)));
        }
        let addrs: reqwest::dns::Addrs = Box::new(self.pinned_addrs.clone().into_iter());
        Box::pin(std::future::ready(Ok(addrs)))
    }
}

fn internal_err(msg: String) -> PortError {
    PortError::new(
        port_error_codes::INTERNAL,
        PortErrorCategory::Internal,
        msg,
        false,
    )
}

pub fn build_http_client(cfg: &AiHttpConfig) -> Result<reqwest::Client, PortError> {
    reqwest::Client::builder()
        .connect_timeout(cfg.connect_timeout)
        .timeout(cfg.total_timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| internal_err(format!("failed to construct HTTP client: {e}")))
}

/// Constructs a `reqwest::Client` with redirects disabled and DNS pinned strictly to `endpoint`.
pub fn build_pinned_http_client_for_endpoint(
    endpoint: &ValidatedEndpoint,
    connect_timeout: Duration,
    total_timeout: Duration,
) -> Result<reqwest::Client, PortError> {
    let resolver = Arc::new(PinnedDnsResolver::new(endpoint)?);
    reqwest::Client::builder()
        .connect_timeout(connect_timeout)
        .timeout(total_timeout)
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(resolver)
        .build()
        .map_err(|e| internal_err(format!("failed to construct pinned HTTP client: {e}")))
}

/// Validates URL syntax, allowlist, AND DNS-resolved IP addresses off the async worker thread,
/// returning the pinned [`ValidatedEndpoint`] (`F-R17-04`).
pub async fn validate_url_with_dns_async(
    policy: &OutboundNetPolicy,
    url: &str,
) -> Result<ValidatedEndpoint, PortError> {
    let (policy_owned, url_owned) = (policy.clone(), url.to_string());
    tokio::task::spawn_blocking(move || policy_owned.validate_url_with_dns(&url_owned))
        .await
        .map_err(|e| internal_err(format!("SSRF DNS verification task failed: {e}")))?
        .map_err(|e| PortError::policy_denied(e.to_string()))
}

/// Validates `url` via bounded DNS resolution and returns a connection-bound pinned
/// `reqwest::Client` alongside the [`ValidatedEndpoint`] (`F-R17-04`).
pub async fn validate_and_build_pinned_client(
    policy: &OutboundNetPolicy,
    url: &str,
    connect_timeout: Duration,
    total_timeout: Duration,
) -> Result<(ValidatedEndpoint, reqwest::Client), PortError> {
    let endpoint = validate_url_with_dns_async(policy, url).await?;
    let client = build_pinned_http_client_for_endpoint(&endpoint, connect_timeout, total_timeout)?;
    Ok((endpoint, client))
}

/// Loads a BYOK secret from a potentially blocking `SecretStore` on Tokio's blocking pool.
pub async fn get_secret_nonblocking(
    secret_store: &Arc<dyn SecretStore>,
    key: SecretKey,
) -> Result<Option<SecretString>, PortError> {
    let store = Arc::clone(secret_store);
    tokio::task::spawn_blocking(move || store.get_secret(&key))
        .await
        .map_err(|e| internal_err(format!("blocking secret lookup task failed: {e}")))?
}

/// Streams a `reqwest::Response` body chunk-by-chunk enforcing `max_bytes` and cancellation.
pub(crate) async fn read_bounded_response_bytes(
    provider_id: &str,
    resp: &mut reqwest::Response,
    max_bytes: usize,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<u8>, PortError> {
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|err| {
        let (msg, _) = Redactor::new().redact_text(&err.to_string());
        PortError::new(
            port_error_codes::NETWORK_ERROR,
            PortErrorCategory::Network,
            format!("{provider_id} failed reading response body: {msg}"),
            true,
        )
    })? {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(PortError::new(
                port_error_codes::SIZE_LIMIT,
                PortErrorCategory::SizeLimit,
                format!("{provider_id} response exceeded max budget of {max_bytes} bytes"),
                false,
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn deadline_exceeded_error(provider_id: &str) -> PortError {
    PortError::new(
        port_error_codes::TIMEOUT,
        PortErrorCategory::Timeout,
        format!("{provider_id} request deadline exceeded"),
        false,
    )
}

fn remaining_budget(
    cfg: &AiHttpConfig,
    started: Instant,
    provider_id: &str,
) -> Result<Duration, PortError> {
    let rem = cfg.overall_deadline.saturating_sub(started.elapsed());
    if rem.is_zero() {
        Err(deadline_exceeded_error(provider_id))
    } else {
        Ok(rem)
    }
}

async fn send_and_read_once(
    req: &BoundedHttpRequest<'_>,
    client: &reqwest::Client,
    attempt_timeout: Duration,
    started: Instant,
    cancel: &dyn CancellationCheck,
) -> (Result<String, PortError>, Option<Duration>) {
    let mut rb = client
        .request(req.method.clone(), req.url)
        .headers(req.headers.clone())
        .timeout(attempt_timeout);
    if let Some(body) = req.json_body {
        rb = rb.json(body);
    }
    let timeout_err = || {
        PortError::new(
            port_error_codes::TIMEOUT,
            PortErrorCategory::Timeout,
            format!("{} request timed out", req.provider_id),
            true,
        )
    };
    let mut resp = match tokio::time::timeout(attempt_timeout, rb.send()).await {
        Ok(Ok(r)) => r,
        Ok(Err(err)) => return (Err(classify_transport_error(req.provider_id, &err)), None),
        Err(_) => return (Err(timeout_err()), None),
    };
    let status = resp.status().as_u16();
    let retry_after = parse_retry_after_secs(resp.headers());
    let body_rem = match remaining_budget(req.cfg, started, req.provider_id) {
        Ok(r) => r,
        Err(e) => return (Err(e), None),
    };
    let buf = match tokio::time::timeout(
        body_rem.min(req.cfg.total_timeout),
        read_bounded_response_bytes(
            req.provider_id,
            &mut resp,
            req.cfg.max_response_bytes,
            cancel,
        ),
    )
    .await
    {
        Ok(Ok(b)) => b,
        Ok(Err(err)) => return (Err(err), retry_after),
        Err(_) => return (Err(timeout_err()), retry_after),
    };
    let Ok(text) = String::from_utf8(buf) else {
        return (
            Err(PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                format!("{} returned non-UTF-8 response body", req.provider_id),
                false,
            )),
            None,
        );
    };
    if (200..300).contains(&status) {
        (Ok(text), None)
    } else {
        (
            Err(classify_http_status(req.provider_id, status, &text)),
            retry_after,
        )
    }
}

async fn execute_bounded_request(
    req: BoundedHttpRequest<'_>,
    cancel: &dyn CancellationCheck,
    observer: Option<&dyn AiRetryObserver>,
) -> Result<String, PortError> {
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }
    let started = Instant::now();
    let _ = remaining_budget(req.cfg, started, req.provider_id)?;
    let (_endpoint, pinned_client) = validate_and_build_pinned_client(
        req.policy,
        req.url,
        req.cfg.connect_timeout,
        req.cfg.total_timeout,
    )
    .await?;

    let attempts = req.max_attempts.max(1);
    let mut attempt = 0u8;
    loop {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let remaining = remaining_budget(req.cfg, started, req.provider_id)?;
        let (res, retry_after) = send_and_read_once(
            &req,
            &pinned_client,
            remaining.min(req.cfg.total_timeout),
            started,
            cancel,
        )
        .await;
        match res {
            Ok(text) => return Ok(text),
            Err(err) => {
                if err.category == PortErrorCategory::Timeout
                    && remaining_budget(req.cfg, started, req.provider_id).is_err()
                {
                    return Err(deadline_exceeded_error(req.provider_id));
                }
                if err.is_retryable() && attempt + 1 < attempts {
                    let delay =
                        compute_retry_delay(req.cfg.retry_base_delay, attempt + 1, retry_after);
                    let rem_after = remaining_budget(req.cfg, started, req.provider_id)?;
                    if delay >= rem_after {
                        return Err(deadline_exceeded_error(req.provider_id));
                    }
                    if let Some(obs) = observer {
                        obs.on_retry(&build_retry_attempt_event(
                            req.provider_id,
                            attempt + 1,
                            attempts,
                            &err,
                            delay,
                        ));
                    }
                    sleep_with_cancellation(delay, cancel).await?;
                    attempt += 1;
                    continue;
                }
                return Err(if err.is_retryable() {
                    format_retry_exhausted_error(err, attempts)
                } else {
                    err
                });
            }
        }
    }
}

/// Executes a bounded JSON POST request with an optional retry telemetry observer.
pub async fn post_json_bounded_with_observer(
    req: BoundedJsonPost<'_>,
    cancel: &dyn CancellationCheck,
    observer: Option<&dyn AiRetryObserver>,
) -> Result<String, PortError> {
    let _ = req.client;
    let max_attempts = req.cfg.max_retries.saturating_add(1).min(5);
    execute_bounded_request(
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
    execute_bounded_request(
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
#[path = "http_transport_test.rs"]
mod tests;
