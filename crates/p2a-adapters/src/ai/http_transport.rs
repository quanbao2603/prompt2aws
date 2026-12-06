//! Shared AI HTTP client limits, DNS-aware SSRF validation, bounded streaming body reader,
//! non-blocking secret lookup, bounded retry, and safe redacted error classification (`P1-6`, `P2-2`).

use std::sync::Arc;
use std::time::Duration;

use p2a_ports::{
    port_error_codes, CancellationCheck, PortError, PortErrorCategory, SecretKey, SecretStore,
    SecretString,
};
use p2a_security::{OutboundNetPolicy, Redactor};
use reqwest::header::HeaderMap;
use reqwest::Method;

pub const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 15;
pub const DEFAULT_TOTAL_TIMEOUT_SECS: u64 = 180;
pub const DEFAULT_MAX_RETRIES: u8 = 4;
pub const DEFAULT_RETRY_BASE_DELAY_MS: u64 = 1000;
pub const MAX_RETRY_AFTER_SECS: u64 = 15;
pub const CANCEL_POLL_INTERVAL_MS: u64 = 200;
pub const MAX_PROVIDER_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct AiHttpConfig {
    pub connect_timeout: Duration,
    pub total_timeout: Duration,
    pub max_retries: u8,
    pub max_response_bytes: usize,
    pub retry_base_delay: Duration,
}

impl Default for AiHttpConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS),
            total_timeout: Duration::from_secs(DEFAULT_TOTAL_TIMEOUT_SECS),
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
    let redactor = Redactor::new();
    let snippet: String = raw_body.chars().take(240).collect();
    let (safe_snippet, _) = redactor.redact_text(&snippet);

    match status {
        401 | 403 => PortError::new(
            port_error_codes::AUTH_FAILED,
            PortErrorCategory::Auth,
            format!(
                "{provider_id} rejected credentials (HTTP {status}) — please check or switch your API key or model: {safe_snippet}"
            ),
            false,
        )
        .with_status(status),
        400 => PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!(
                "{provider_id} rejected request (HTTP 400) — verify the selected model supports image/JSON input or switch models: {safe_snippet}"
            ),
            false,
        )
        .with_status(status),
        429 => PortError::new(
            port_error_codes::RATE_LIMITED,
            PortErrorCategory::RateLimited,
            format!("{provider_id} rate limit exceeded (HTTP 429): {safe_snippet}"),
            true,
        )
        .with_status(status),
        408 => PortError::new(
            port_error_codes::TIMEOUT,
            PortErrorCategory::Timeout,
            format!("{provider_id} request timed out (HTTP 408)"),
            true,
        )
        .with_status(status),
        500..=599 => PortError::new(
            port_error_codes::NETWORK_ERROR,
            PortErrorCategory::Network,
            format!("{provider_id} transient server error (HTTP {status}): {safe_snippet}"),
            true,
        )
        .with_status(status),
        _ => PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("{provider_id} rejected request (HTTP {status}): {safe_snippet}"),
            false,
        )
        .with_status(status),
    }
}

pub fn build_http_client(cfg: &AiHttpConfig) -> Result<reqwest::Client, PortError> {
    reqwest::Client::builder()
        .connect_timeout(cfg.connect_timeout)
        .timeout(cfg.total_timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|err| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed to construct HTTP client: {err}"),
                false,
            )
        })
}

/// Validates URL syntax, allowlist, AND DNS-resolved IP addresses off the async worker thread
/// so DNS lookups never block Tokio (`AGENTS.md` §12 & `P0-5`).
pub async fn validate_url_with_dns_async(
    policy: &OutboundNetPolicy,
    url: &str,
) -> Result<(), PortError> {
    let policy_owned = policy.clone();
    let url_owned = url.to_string();
    tokio::task::spawn_blocking(move || policy_owned.validate_url_with_dns(&url_owned))
        .await
        .map_err(|err| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("SSRF DNS verification task failed: {err}"),
                false,
            )
        })?
        .map(|_| ())
        .map_err(|err| {
            PortError::new(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                err.to_string(),
                false,
            )
        })
}

/// Loads a BYOK secret from a potentially blocking `SecretStore` (e.g. OS keyring IPC)
/// on Tokio's blocking pool so async worker threads are never blocked (`P1-6`).
pub async fn get_secret_nonblocking(
    secret_store: &Arc<dyn SecretStore>,
    key: SecretKey,
) -> Result<Option<SecretString>, PortError> {
    let store = Arc::clone(secret_store);
    tokio::task::spawn_blocking(move || store.get_secret(&key))
        .await
        .map_err(|err| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("blocking secret lookup task failed: {err}"),
                false,
            )
        })?
}

/// Streams a `reqwest::Response` body chunk-by-chunk while strictly enforcing `max_bytes` and
/// cooperative cancellation so oversized responses abort immediately without unbounded buffering.
pub(crate) async fn read_bounded_response_bytes(
    provider_id: &str,
    resp: &mut reqwest::Response,
    max_bytes: usize,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<u8>, PortError> {
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|err| {
        let redactor = Redactor::new();
        let (msg, _) = redactor.redact_text(&err.to_string());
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
    let factor = 1u32.checked_shl(shift).unwrap_or(u32::MAX);
    let exp_delay = base_delay.saturating_mul(factor);
    let max_cap = Duration::from_secs(MAX_RETRY_AFTER_SECS);
    match retry_after {
        Some(ra) => exp_delay.max(ra).min(max_cap),
        None => exp_delay.min(max_cap),
    }
}

pub(crate) async fn sleep_with_cancellation(
    delay: Duration,
    cancel: &dyn CancellationCheck,
) -> Result<(), PortError> {
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }
    if delay.is_zero() {
        return Ok(());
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
    let redactor = Redactor::new();
    let (clean_msg, _) = redactor.redact_text(&err.message);
    if attempts > 1 {
        err.message = format!(
            "{clean_msg}; failed after {attempts}/{attempts} attempts — please switch API key or model"
        );
    } else {
        err.message = clean_msg;
    }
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
    let redactor = Redactor::new();
    let (msg, _) = redactor.redact_text(&err.to_string());
    PortError::new(
        port_error_codes::NETWORK_ERROR,
        PortErrorCategory::Network,
        format!("{provider_id} transport error: {msg}"),
        err.is_connect() || err.is_body(),
    )
}

async fn execute_bounded_request(
    req: BoundedHttpRequest<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<String, PortError> {
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }

    validate_url_with_dns_async(req.policy, req.url).await?;

    let attempts = req.max_attempts.max(1);
    let mut last_err: Option<PortError> = None;
    let mut pending_delay: Option<Duration> = None;

    for attempt in 0..attempts {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        if attempt > 0 {
            let delay = pending_delay
                .take()
                .unwrap_or_else(|| compute_retry_delay(req.cfg.retry_base_delay, attempt, None));
            sleep_with_cancellation(delay, cancel).await?;
        }

        let mut req_builder = req
            .client
            .request(req.method.clone(), req.url)
            .headers(req.headers.clone());
        if let Some(body) = req.json_body {
            req_builder = req_builder.json(body);
        }

        let mut resp = match req_builder.send().await {
            Ok(r) => r,
            Err(err) => {
                let port_err = classify_transport_error(req.provider_id, &err);
                if port_err.is_retryable() && attempt + 1 < attempts {
                    pending_delay = Some(compute_retry_delay(
                        req.cfg.retry_base_delay,
                        attempt + 1,
                        None,
                    ));
                    last_err = Some(port_err);
                    continue;
                }
                return Err(if port_err.is_retryable() {
                    format_retry_exhausted_error(port_err, attempts)
                } else {
                    port_err
                });
            }
        };

        let status = resp.status().as_u16();
        let retry_after = parse_retry_after_secs(resp.headers());
        let buf = match read_bounded_response_bytes(
            req.provider_id,
            &mut resp,
            req.cfg.max_response_bytes,
            cancel,
        )
        .await
        {
            Ok(b) => b,
            Err(err) => {
                if err.is_retryable() && attempt + 1 < attempts {
                    pending_delay = Some(compute_retry_delay(
                        req.cfg.retry_base_delay,
                        attempt + 1,
                        retry_after,
                    ));
                    last_err = Some(err);
                    continue;
                }
                return Err(if err.is_retryable() {
                    format_retry_exhausted_error(err, attempts)
                } else {
                    err
                });
            }
        };

        let text = String::from_utf8(buf).map_err(|_| {
            PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                format!("{} returned non-UTF-8 response body", req.provider_id),
                false,
            )
        })?;

        if (200..300).contains(&status) {
            return Ok(text);
        }

        let err = classify_http_status(req.provider_id, status, &text);
        if err.is_retryable() && attempt + 1 < attempts {
            pending_delay = Some(compute_retry_delay(
                req.cfg.retry_base_delay,
                attempt + 1,
                retry_after,
            ));
            last_err = Some(err);
            continue;
        }
        return Err(if err.is_retryable() {
            format_retry_exhausted_error(err, attempts)
        } else {
            err
        });
    }

    let fallback = last_err.unwrap_or_else(|| {
        PortError::new(
            port_error_codes::INTERNAL,
            PortErrorCategory::Internal,
            format!(
                "{} exhausted retry attempts without a response",
                req.provider_id
            ),
            false,
        )
    });
    Err(format_retry_exhausted_error(fallback, attempts))
}

/// Executes a bounded JSON POST request enforcing DNS-aware SSRF allowlist, redirects disabled,
/// cancellation, streaming size ceiling (`max_response_bytes`), and bounded retry on retryable errors.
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

/// Executes a bounded HTTP GET enforcing DNS-aware SSRF allowlist, redirects disabled,
/// cancellation, and streaming byte cap (no retries).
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
        let mut headers = HeaderMap::new();
        assert_eq!(parse_retry_after_secs(&headers), None);

        headers.insert(RETRY_AFTER, HeaderValue::from_static(" 7 "));
        assert_eq!(
            parse_retry_after_secs(&headers),
            Some(Duration::from_secs(7))
        );

        headers.insert(RETRY_AFTER, HeaderValue::from_static("120"));
        assert_eq!(
            parse_retry_after_secs(&headers),
            Some(Duration::from_secs(MAX_RETRY_AFTER_SECS))
        );

        let base = Duration::from_millis(DEFAULT_RETRY_BASE_DELAY_MS);
        assert_eq!(compute_retry_delay(base, 1, None), Duration::from_secs(1));
        assert_eq!(compute_retry_delay(base, 2, None), Duration::from_secs(2));
        assert_eq!(compute_retry_delay(base, 3, None), Duration::from_secs(4));
        assert_eq!(compute_retry_delay(base, 4, None), Duration::from_secs(8));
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
}
