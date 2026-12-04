//! Shared HTTP client limits, SSRF validation, bounded retry, and safe error classification.

use std::time::Duration;

use p2a_ports::{port_error_codes, CancellationCheck, PortError, PortErrorCategory};
use p2a_security::{OutboundNetPolicy, Redactor};
use reqwest::header::HeaderMap;

pub const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 15;
pub const DEFAULT_TOTAL_TIMEOUT_SECS: u64 = 90;
pub const DEFAULT_MAX_RETRIES: u8 = 2;
pub const MAX_PROVIDER_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct AiHttpConfig {
    pub connect_timeout: Duration,
    pub total_timeout: Duration,
    pub max_retries: u8,
    pub max_response_bytes: usize,
}

impl Default for AiHttpConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS),
            total_timeout: Duration::from_secs(DEFAULT_TOTAL_TIMEOUT_SECS),
            max_retries: DEFAULT_MAX_RETRIES,
            max_response_bytes: MAX_PROVIDER_RESPONSE_BYTES,
        }
    }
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
            format!("{provider_id} rejected credentials (HTTP {status}): {safe_snippet}"),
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

/// Executes a bounded JSON POST request enforcing SSRF allowlist, redirects disabled,
/// cancellation, size ceiling (`max_response_bytes`), and bounded retry on retryable errors.
#[allow(clippy::too_many_arguments)]
pub async fn post_json_bounded(
    provider_id: &str,
    client: &reqwest::Client,
    policy: &OutboundNetPolicy,
    cfg: &AiHttpConfig,
    url: &str,
    headers: HeaderMap,
    body: &serde_json::Value,
    cancel: &dyn CancellationCheck,
) -> Result<String, PortError> {
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }

    policy.validate_url(url).map_err(|err| {
        PortError::new(
            port_error_codes::POLICY_DENIED,
            PortErrorCategory::PolicyDenied,
            err.to_string(),
            false,
        )
    })?;

    let max_attempts = cfg.max_retries.saturating_add(1).min(3);
    let mut last_err: Option<PortError> = None;

    for attempt in 0..max_attempts {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        if attempt > 0 {
            let backoff_ms = 250u64.saturating_mul(1u64 << attempt);
            tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
        }

        let send_res = client
            .post(url)
            .headers(headers.clone())
            .json(body)
            .send()
            .await;

        let mut resp = match send_res {
            Ok(r) => r,
            Err(err) => {
                let port_err = if err.is_timeout() {
                    PortError::new(
                        port_error_codes::TIMEOUT,
                        PortErrorCategory::Timeout,
                        format!("{provider_id} request timed out"),
                        true,
                    )
                } else {
                    let redactor = Redactor::new();
                    let (msg, _) = redactor.redact_text(&err.to_string());
                    PortError::new(
                        port_error_codes::NETWORK_ERROR,
                        PortErrorCategory::Network,
                        format!("{provider_id} transport error: {msg}"),
                        err.is_connect(),
                    )
                };
                if port_err.is_retryable() && attempt + 1 < max_attempts {
                    last_err = Some(port_err);
                    continue;
                }
                return Err(port_err);
            }
        };

        let status = resp.status().as_u16();
        let mut buf: Vec<u8> = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|err| {
            PortError::new(
                port_error_codes::NETWORK_ERROR,
                PortErrorCategory::Network,
                format!("{provider_id} failed reading response body: {err}"),
                true,
            )
        })? {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            if buf.len().saturating_add(chunk.len()) > cfg.max_response_bytes {
                return Err(PortError::new(
                    port_error_codes::SIZE_LIMIT,
                    PortErrorCategory::SizeLimit,
                    format!(
                        "{provider_id} response exceeded max budget of {} bytes",
                        cfg.max_response_bytes
                    ),
                    false,
                ));
            }
            buf.extend_from_slice(&chunk);
        }

        let text = String::from_utf8(buf).map_err(|_| {
            PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                format!("{provider_id} returned non-UTF-8 response body"),
                false,
            )
        })?;

        if (200..300).contains(&status) {
            return Ok(text);
        }

        let err = classify_http_status(provider_id, status, &text);
        if err.is_retryable() && attempt + 1 < max_attempts {
            last_err = Some(err);
            continue;
        }
        return Err(err);
    }

    Err(last_err.unwrap_or_else(|| {
        PortError::new(
            port_error_codes::INTERNAL,
            PortErrorCategory::Internal,
            format!("{provider_id} exhausted retry attempts without a response"),
            false,
        )
    }))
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
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }

    policy.validate_url(url).map_err(|err| {
        PortError::new(
            port_error_codes::POLICY_DENIED,
            PortErrorCategory::PolicyDenied,
            err.to_string(),
            false,
        )
    })?;

    let send_res = client.get(url).headers(headers).send().await;
    let mut resp = match send_res {
        Ok(r) => r,
        Err(err) => {
            if err.is_timeout() {
                return Err(PortError::new(
                    port_error_codes::TIMEOUT,
                    PortErrorCategory::Timeout,
                    format!("{provider_id} probe timed out"),
                    true,
                ));
            }
            let redactor = Redactor::new();
            let (msg, _) = redactor.redact_text(&err.to_string());
            return Err(PortError::new(
                port_error_codes::NETWORK_ERROR,
                PortErrorCategory::Network,
                format!("{provider_id} transport error: {msg}"),
                err.is_connect(),
            ));
        }
    };

    let status = resp.status().as_u16();
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|err| {
        PortError::new(
            port_error_codes::NETWORK_ERROR,
            PortErrorCategory::Network,
            format!("{provider_id} failed reading response body: {err}"),
            true,
        )
    })? {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        if buf.len().saturating_add(chunk.len()) > cfg.max_response_bytes {
            return Err(PortError::new(
                port_error_codes::SIZE_LIMIT,
                PortErrorCategory::SizeLimit,
                format!(
                    "{provider_id} response exceeded max budget of {} bytes",
                    cfg.max_response_bytes
                ),
                false,
            ));
        }
        buf.extend_from_slice(&chunk);
    }

    let text = String::from_utf8(buf).map_err(|_| {
        PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("{provider_id} returned non-UTF-8 response body"),
            false,
        )
    })?;

    if (200..300).contains(&status) {
        return Ok(text);
    }
    Err(classify_http_status(provider_id, status, &text))
}
