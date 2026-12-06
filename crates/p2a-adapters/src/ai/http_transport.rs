//! Shared AI HTTP client limits, DNS-aware SSRF validation, bounded streaming body reader,
//! non-blocking secret lookup, bounded retry, and safe redacted error classification (`P1-6`, `P2-2`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_ports::{
    port_error_codes, CancellationCheck, PortError, PortErrorCategory, SecretKey, SecretStore,
    SecretString,
};
use p2a_security::{OutboundNetPolicy, Redactor};
use reqwest::header::HeaderMap;
use reqwest::Method;

pub const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 15;
pub const DEFAULT_TOTAL_TIMEOUT_SECS: u64 = 180;
pub const DEFAULT_OVERALL_DEADLINE_SECS: u64 = 345;
pub const DEFAULT_MAX_RETRIES: u8 = 4;
pub const DEFAULT_RETRY_BASE_DELAY_MS: u64 = 1000;
pub const MAX_RETRY_AFTER_SECS: u64 = 15;
pub const CANCEL_POLL_INTERVAL_MS: u64 = 200;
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

/// Cohesive request parameters for [`post_json_bounded`].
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
    client: &'a reqwest::Client,
    policy: &'a OutboundNetPolicy,
    cfg: &'a AiHttpConfig,
    method: Method,
    url: &'a str,
    headers: HeaderMap,
    json_body: Option<&'a serde_json::Value>,
    max_attempts: u8,
}

/// Classifies an HTTP status code into a typed, secret-free `PortError`.
///
/// Only `408`, `429`, and `5xx` are marked `retryable = true`.
/// `400`, `401`, `403`, `404` are strictly non-retryable.
pub fn classify_http_status(provider_id: &str, status: u16, raw_body: &str) -> PortError {
    let snippet: String = raw_body.chars().take(240).collect();
    let (safe_snippet, _) = Redactor::new().redact_text(&snippet);
    let (code, cat, retry, suffix) = match status {
        401 | 403 => (port_error_codes::AUTH_FAILED, PortErrorCategory::Auth, false, format!("rejected credentials (HTTP {status}) — please check or switch your API key or model: {safe_snippet}")),
        400 => (port_error_codes::INVALID_RESPONSE, PortErrorCategory::InvalidResponse, false, format!("rejected request (HTTP 400) — verify the selected model supports image/JSON input or switch models: {safe_snippet}")),
        429 => (port_error_codes::RATE_LIMITED, PortErrorCategory::RateLimited, true, format!("rate limit exceeded (HTTP 429): {safe_snippet}")),
        408 => (port_error_codes::TIMEOUT, PortErrorCategory::Timeout, true, "request timed out (HTTP 408)".to_string()),
        500..=599 => (port_error_codes::NETWORK_ERROR, PortErrorCategory::Network, true, format!("transient server error (HTTP {status}): {safe_snippet}")),
        _ => (port_error_codes::INVALID_RESPONSE, PortErrorCategory::InvalidResponse, false, format!("rejected request (HTTP {status}): {safe_snippet}")),
    };
    PortError::new(code, cat, format!("{provider_id} {suffix}"), retry).with_status(status)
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

/// Validates URL syntax, allowlist, AND DNS-resolved IP addresses off the async worker thread.
pub async fn validate_url_with_dns_async(
    policy: &OutboundNetPolicy,
    url: &str,
) -> Result<(), PortError> {
    let (policy_owned, url_owned) = (policy.clone(), url.to_string());
    tokio::task::spawn_blocking(move || policy_owned.validate_url_with_dns(&url_owned))
        .await
        .map_err(|e| internal_err(format!("SSRF DNS verification task failed: {e}")))?
        .map(|_| ())
        .map_err(|e| PortError::policy_denied(e.to_string()))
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

pub(crate) fn parse_retry_after_secs(headers: &HeaderMap) -> Option<Duration> {
    let raw = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    let secs = raw.trim().parse::<u64>().ok()?;
    Some(Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS)))
}

pub(crate) fn compute_retry_delay(
    base_delay: Duration,
    retry_attempt: u8,
    retry_after: Option<Duration>,
) -> Duration {
    let shift = u32::from(retry_attempt.saturating_sub(1).min(10));
    let exp_delay = base_delay.saturating_mul(1u32.checked_shl(shift).unwrap_or(u32::MAX));
    let max_cap = Duration::from_secs(MAX_RETRY_AFTER_SECS);
    retry_after
        .map_or(exp_delay, |ra| exp_delay.max(ra))
        .min(max_cap)
}

pub(crate) async fn sleep_with_cancellation(
    delay: Duration,
    cancel: &dyn CancellationCheck,
) -> Result<(), PortError> {
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }
    let slice_cap = Duration::from_millis(CANCEL_POLL_INTERVAL_MS);
    let mut remaining = delay;
    while !remaining.is_zero() {
        let step = remaining.min(slice_cap);
        tokio::time::sleep(step).await;
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        remaining = remaining.saturating_sub(step);
    }
    Ok(())
}

pub(crate) fn format_retry_exhausted_error(mut err: PortError, attempts: u8) -> PortError {
    let (clean_msg, _) = Redactor::new().redact_text(&err.message);
    err.message = if attempts > 1 {
        format!("{clean_msg}; failed after {attempts}/{attempts} attempts — please switch API key or model")
    } else {
        clean_msg
    };
    err
}

fn classify_transport_error(provider_id: &str, err: &reqwest::Error) -> PortError {
    if err.is_timeout() {
        return PortError::new(
            port_error_codes::TIMEOUT,
            PortErrorCategory::Timeout,
            format!("{provider_id} request timed out"),
            true,
        );
    }
    let (msg, _) = Redactor::new().redact_text(&err.to_string());
    PortError::new(
        port_error_codes::NETWORK_ERROR,
        PortErrorCategory::Network,
        format!("{provider_id} transport error: {msg}"),
        err.is_connect() || err.is_body(),
    )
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
    attempt_timeout: Duration,
    started: Instant,
    cancel: &dyn CancellationCheck,
) -> (Result<String, PortError>, Option<Duration>) {
    let mut rb = req
        .client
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
) -> Result<String, PortError> {
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }
    let started = Instant::now();
    let _ = remaining_budget(req.cfg, started, req.provider_id)?;
    validate_url_with_dns_async(req.policy, req.url).await?;

    let attempts = req.max_attempts.max(1);
    let mut pending_delay: Option<Duration> = None;
    let mut attempt = 0u8;
    loop {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let mut remaining = remaining_budget(req.cfg, started, req.provider_id)?;
        if attempt > 0 {
            let delay = pending_delay
                .take()
                .unwrap_or_else(|| compute_retry_delay(req.cfg.retry_base_delay, attempt, None));
            if delay >= remaining {
                return Err(deadline_exceeded_error(req.provider_id));
            }
            sleep_with_cancellation(delay.min(remaining), cancel).await?;
            remaining = remaining_budget(req.cfg, started, req.provider_id)?;
        }
        let (res, retry_after) =
            send_and_read_once(&req, remaining.min(req.cfg.total_timeout), started, cancel).await;
        match res {
            Ok(text) => return Ok(text),
            Err(err) => {
                if err.category == PortErrorCategory::Timeout
                    && remaining_budget(req.cfg, started, req.provider_id).is_err()
                {
                    return Err(deadline_exceeded_error(req.provider_id));
                }
                if err.is_retryable() && attempt + 1 < attempts {
                    pending_delay = Some(compute_retry_delay(
                        req.cfg.retry_base_delay,
                        attempt + 1,
                        retry_after,
                    ));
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

/// Executes a bounded JSON POST request enforcing SSRF allowlist, redirects disabled, cancellation,
/// streaming size ceiling (`max_response_bytes`), overall deadline, and bounded retry.
pub async fn post_json_bounded(
    req: BoundedJsonPost<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<String, PortError> {
    let max_attempts = req.cfg.max_retries.saturating_add(1).min(5);
    execute_bounded_request(
        BoundedHttpRequest {
            provider_id: req.provider_id,
            client: req.client,
            policy: req.policy,
            cfg: req.cfg,
            method: Method::POST,
            url: req.url,
            headers: req.headers,
            json_body: Some(req.body),
            max_attempts,
        },
        cancel,
    )
    .await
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
    execute_bounded_request(
        BoundedHttpRequest {
            provider_id,
            client,
            policy,
            cfg,
            method: Method::GET,
            url,
            headers,
            json_body: None,
            max_attempts: 1,
        },
        cancel,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderValue, RETRY_AFTER};

    #[test]
    fn retry_after_and_exponential_backoff_clamp_to_15_seconds() {
        let mut h = HeaderMap::new();
        assert_eq!(parse_retry_after_secs(&h), None);
        h.insert(RETRY_AFTER, HeaderValue::from_static(" 7 "));
        assert_eq!(parse_retry_after_secs(&h), Some(Duration::from_secs(7)));
        h.insert(RETRY_AFTER, HeaderValue::from_static("120"));
        assert_eq!(
            parse_retry_after_secs(&h),
            Some(Duration::from_secs(MAX_RETRY_AFTER_SECS))
        );

        let base = Duration::from_millis(DEFAULT_RETRY_BASE_DELAY_MS);
        for (a, s) in [(1, 1), (2, 2), (3, 4), (4, 8)] {
            assert_eq!(compute_retry_delay(base, a, None), Duration::from_secs(s));
        }
        assert_eq!(compute_retry_delay(Duration::ZERO, 1, None), Duration::ZERO);
        assert_eq!(
            compute_retry_delay(base, 1, Some(Duration::from_secs(15))),
            Duration::from_secs(15)
        );
    }

    #[test]
    fn format_retry_exhausted_only_appends_guidance_when_attempts_gt_one() {
        let err = classify_http_status("openai_compatible", 503, "sk-proj-secret1234567890abcd");
        let single = format_retry_exhausted_error(err.clone(), 1);
        assert!(!single.message.contains("1/1 attempts"));
        assert!(!single.message.contains("please switch API key or model"));
        assert!(!single.message.contains("sk-proj-secret1234567890abcd"));

        let five = format_retry_exhausted_error(err, 5);
        assert!(five
            .message
            .contains("failed after 5/5 attempts — please switch API key or model"));
        assert!(!five.message.contains("sk-proj-secret1234567890abcd"));
    }

    async fn assert_deadline_case(
        delay_ms: u64,
        reply: &'static str,
        total_ms: u64,
        overall_ms: u64,
        base_ms: u64,
        max_ms: u64,
    ) -> Result<(), Box<dyn std::error::Error>> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = l.local_addr()?;
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                tokio::spawn(async move {
                    let mut b = [0u8; 1024];
                    let _ = s.read(&mut b).await;
                    if delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    }
                    if !reply.is_empty() {
                        let _ = s.write_all(reply.as_bytes()).await;
                    }
                });
            }
        });
        let cfg = AiHttpConfig {
            total_timeout: Duration::from_millis(total_ms),
            overall_deadline: Duration::from_millis(overall_ms),
            max_retries: 3,
            retry_base_delay: Duration::from_millis(base_ms),
            ..AiHttpConfig::default()
        };
        let client = build_http_client(&cfg)?;
        let policy = OutboundNetPolicy::for_loopback_test(addr.port());
        let (url, body) = (
            format!("http://{addr}/v1/chat"),
            serde_json::json!({"ok": true}),
        );
        let t0 = Instant::now();
        let err = post_json_bounded(
            BoundedJsonPost {
                provider_id: "test",
                client: &client,
                policy: &policy,
                cfg: &cfg,
                url: &url,
                headers: HeaderMap::new(),
                body: &body,
            },
            &p2a_ports::NeverCancelled,
        )
        .await
        .err()
        .ok_or("expected deadline timeout")?;
        assert_eq!(err.category, PortErrorCategory::Timeout);
        assert!(err.message.contains("request deadline exceeded"));
        assert!(t0.elapsed() < Duration::from_millis(max_ms));
        Ok(())
    }

    #[tokio::test]
    async fn overall_deadline_clamps_slow_attempt_and_fast_fails_before_excess_backoff(
    ) -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(
            AiHttpConfig::default().overall_deadline,
            Duration::from_secs(DEFAULT_OVERALL_DEADLINE_SECS)
        );
        assert_deadline_case(5_000, "", 10_000, 120, 10, 1_000).await?;
        assert_deadline_case(0, "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy", 10_000, 150, 450, 250).await
    }
}
