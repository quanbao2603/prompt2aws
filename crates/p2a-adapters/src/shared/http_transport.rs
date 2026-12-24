//! Shared HTTP execution limits, DNS-pinned pooling, cooperative `tokio::select!`
//! cancellation, and bounded response readers (`F-R17-04`, `S2-5`).

use std::time::{Duration, Instant};

use p2a_ports::{
    port_error_codes, AiRetryObserver, CancellationCheck, PortError, PortErrorCategory,
};
use p2a_security::{OutboundNetPolicy, Redactor};
use reqwest::header::HeaderMap;
use reqwest::Method;

pub use super::http_client::{
    build_pinned_http_client_for_endpoint, get_secret_nonblocking,
    validate_and_build_pinned_client, validate_and_get_pooled_client, validate_url_with_dns_async,
    PinnedDnsResolver, ValidatedDnsResolver,
};
#[cfg(feature = "bedrock")]
pub(crate) use super::http_streaming::read_streaming_binary_chunks;
pub(crate) use super::http_streaming::{post_json_streaming_lines, with_sse_accept_header};
pub use super::retry_policy::{
    classify_http_status, DEFAULT_MAX_RETRIES, DEFAULT_RETRY_BASE_DELAY_MS, MAX_RETRY_AFTER_SECS,
};
use super::retry_policy::{
    classify_transport_error, parse_retry_after_secs, remaining_budget, retry_with_cancel_from,
    wait_cancelled, AttemptFailure, RetryPolicySpec,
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

pub(crate) enum SendOutcome {
    Response(reqwest::Response),
    Transport(reqwest::Error),
    TimedOut,
    Cancelled,
}

/// Races `rb.send()` against `attempt_timeout` and cooperative `cancel` via `tokio::select!`.
pub(crate) async fn send_with_cancel(
    rb: reqwest::RequestBuilder,
    attempt_timeout: Duration,
    cancel: &dyn CancellationCheck,
) -> SendOutcome {
    if cancel.is_cancelled() {
        return SendOutcome::Cancelled;
    }
    tokio::select! {
        biased;
        _ = wait_cancelled(cancel) => SendOutcome::Cancelled,
        res = tokio::time::timeout(attempt_timeout, rb.send()) => match res {
            Ok(Ok(resp)) => SendOutcome::Response(resp),
            Ok(Err(err)) => SendOutcome::Transport(err),
            Err(_) => SendOutcome::TimedOut,
        }
    }
}

/// Streams a `reqwest::Response` body chunk-by-chunk enforcing `max_bytes` and `tokio::select!` cancellation.
pub(crate) async fn read_bounded_response_bytes(
    provider_id: &str,
    resp: &mut reqwest::Response,
    max_bytes: usize,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<u8>, PortError> {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let chunk_opt = tokio::select! {
            biased;
            _ = wait_cancelled(cancel) => return Err(PortError::cancelled()),
            res = resp.chunk() => res.map_err(|err| {
                let (msg, _) = Redactor::new().redact_text(&err.to_string());
                PortError::new(
                    port_error_codes::NETWORK_ERROR,
                    PortErrorCategory::Network,
                    format!("{provider_id} failed reading response body: {msg}"),
                    true,
                )
            })?,
        };
        let Some(chunk) = chunk_opt else {
            break;
        };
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

async fn send_and_read_once(
    req: &BoundedHttpRequest<'_>,
    client: &reqwest::Client,
    attempt_timeout: Duration,
    started: Instant,
    cancel: &dyn CancellationCheck,
) -> Result<String, AttemptFailure> {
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
    let mut resp = match send_with_cancel(rb, attempt_timeout, cancel).await {
        SendOutcome::Response(r) => r,
        SendOutcome::Cancelled => return Err(AttemptFailure::new(PortError::cancelled(), None)),
        SendOutcome::Transport(err) => {
            return Err(AttemptFailure::new(
                classify_transport_error(req.provider_id, &err),
                None,
            ))
        }
        SendOutcome::TimedOut => return Err(AttemptFailure::new(timeout_err(), None)),
    };
    let status = resp.status().as_u16();
    let retry_after = parse_retry_after_secs(resp.headers());
    let body_rem = remaining_budget(Some(req.cfg.overall_deadline), started, req.provider_id)
        .map_err(|e| AttemptFailure::new(e, None))?
        .unwrap_or(req.cfg.total_timeout);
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
        Ok(Err(err)) => return Err(AttemptFailure::new(err, retry_after)),
        Err(_) => return Err(AttemptFailure::new(timeout_err(), retry_after)),
    };
    let Ok(text) = String::from_utf8(buf) else {
        return Err(AttemptFailure::new(
            PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                format!("{} returned non-UTF-8 response body", req.provider_id),
                false,
            ),
            None,
        ));
    };
    if (200..300).contains(&status) {
        Ok(text)
    } else {
        Err(AttemptFailure::new(
            classify_http_status(req.provider_id, status, &text),
            retry_after,
        ))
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
    let _ = remaining_budget(Some(req.cfg.overall_deadline), started, req.provider_id)?;
    let (_endpoint, pooled_client) = validate_and_get_pooled_client(
        req.policy,
        req.url,
        req.cfg.connect_timeout,
        req.cfg.total_timeout,
    )
    .await?;

    let spec = RetryPolicySpec {
        provider_id: req.provider_id,
        max_attempts: req.max_attempts.max(1),
        base_delay: req.cfg.retry_base_delay,
        max_retry_after: Duration::from_secs(MAX_RETRY_AFTER_SECS),
        overall_deadline: Some(req.cfg.overall_deadline),
        attempt_timeout: req.cfg.total_timeout,
        format_exhausted_for_ai: true,
        observer,
    };
    retry_with_cancel_from(&spec, started, cancel, |attempt_timeout| {
        send_and_read_once(&req, &pooled_client, attempt_timeout, started, cancel)
    })
    .await
}

/// Executes a bounded JSON POST request with an optional retry telemetry observer.
pub async fn post_json_bounded_with_observer(
    req: BoundedJsonPost<'_>,
    cancel: &dyn CancellationCheck,
    observer: Option<&dyn AiRetryObserver>,
) -> Result<String, PortError> {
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
    policy: &OutboundNetPolicy,
    cfg: &AiHttpConfig,
    url: &str,
    headers: HeaderMap,
    cancel: &dyn CancellationCheck,
) -> Result<String, PortError> {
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
