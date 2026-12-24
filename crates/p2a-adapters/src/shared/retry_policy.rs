//! Unified bounded retry engine (`retry_with_cancel`), backoff calculation, `Retry-After`
//! clamping, HTTP/transport error classification, and cooperative cancellation (`WL-4`, `S2-5`).

use std::future::Future;
use std::time::{Duration, Instant};

use p2a_ports::{
    port_error_codes, AiRetryAttemptEvent, AiRetryObserver, CancellationCheck, PortError,
    PortErrorCategory,
};
use p2a_security::Redactor;
use reqwest::header::HeaderMap;

pub const DEFAULT_MAX_RETRIES: u8 = 4;
pub const DEFAULT_RETRY_BASE_DELAY_MS: u64 = 1000;
pub const MAX_RETRY_AFTER_SECS: u64 = 15;
pub const CANCEL_SELECT_POLL_MS: u64 = 25;

/// Polls cooperative cancellation every [`CANCEL_SELECT_POLL_MS`] for `tokio::select!`.
pub(crate) async fn wait_cancelled(cancel: &dyn CancellationCheck) {
    while !cancel.is_cancelled() {
        tokio::time::sleep(Duration::from_millis(CANCEL_SELECT_POLL_MS)).await;
    }
}

/// Sleeps for `delay` while aborting immediately when `cancel` becomes signalled.
pub(crate) async fn sleep_with_cancel(
    delay: Duration,
    cancel: &dyn CancellationCheck,
) -> Result<(), PortError> {
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }
    if delay.is_zero() {
        return Ok(());
    }
    tokio::select! {
        biased;
        _ = wait_cancelled(cancel) => Err(PortError::cancelled()),
        _ = tokio::time::sleep(delay) => Ok(()),
    }
}

/// Classifies an HTTP status code into a typed, secret-free `PortError`.
///
/// Only `408`, `429`, and `5xx` are marked `retryable = true`.
/// `400`, `401`, `403`, `404` are strictly non-retryable and NEVER emit retry events.
pub fn classify_http_status(provider_id: &str, status: u16, raw_body: &str) -> PortError {
    let snippet: String = raw_body.chars().take(240).collect();
    let (safe, _) = Redactor::new().redact_text(&snippet);
    let (code, cat, retry, suffix) = match status {
        401 | 403 => (
            port_error_codes::AUTH_FAILED,
            PortErrorCategory::Auth,
            false,
            format!(
                "rejected credentials (HTTP {status}) — please check or switch your API key or model: {safe}"
            ),
        ),
        400 => (
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            false,
            format!(
                "rejected request (HTTP 400) — verify the selected model supports image/JSON input or switch models: {safe}"
            ),
        ),
        429 => (
            port_error_codes::RATE_LIMITED,
            PortErrorCategory::RateLimited,
            true,
            format!("rate limit exceeded (HTTP 429): {safe}"),
        ),
        408 => (
            port_error_codes::TIMEOUT,
            PortErrorCategory::Timeout,
            true,
            "request timed out (HTTP 408)".to_string(),
        ),
        500..=599 => (
            port_error_codes::NETWORK_ERROR,
            PortErrorCategory::Network,
            true,
            format!("transient server error (HTTP {status}): {safe}"),
        ),
        _ => (
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            false,
            format!("rejected request (HTTP {status}): {safe}"),
        ),
    };
    PortError::new(code, cat, format!("{provider_id} {suffix}"), retry).with_status(status)
}

pub(crate) fn classify_transport_error(provider_id: &str, err: &reqwest::Error) -> PortError {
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

pub(crate) fn parse_retry_after_secs(headers: &HeaderMap) -> Option<Duration> {
    let raw = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    let secs = raw.trim().parse::<u64>().ok()?;
    Some(Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS)))
}

pub(crate) fn compute_retry_delay_capped(
    base_delay: Duration,
    retry_attempt: u8,
    retry_after: Option<Duration>,
    max_cap: Duration,
) -> Duration {
    let shift = u32::from(retry_attempt.saturating_sub(1).min(10));
    let exp_delay = base_delay.saturating_mul(1u32.checked_shl(shift).unwrap_or(u32::MAX));
    retry_after
        .map_or(exp_delay, |ra| exp_delay.max(ra.min(max_cap)))
        .min(max_cap)
}

pub(crate) fn format_retry_exhausted_error(mut err: PortError, attempts: u8) -> PortError {
    let (clean_msg, _) = Redactor::new().redact_text(&err.message);
    err.message = if attempts > 1 {
        format!(
            "{clean_msg}; failed after {attempts}/{attempts} attempts — please switch API key or model"
        )
    } else {
        clean_msg
    };
    err
}

/// Builds a secret-free, body-free retry attempt event emitted before backoff sleep.
pub(crate) fn build_retry_attempt_event(
    provider_id: &str,
    attempt: u8,
    max_attempts: u8,
    err: &PortError,
    delay: Duration,
) -> AiRetryAttemptEvent {
    let delay_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX);
    let reason = if let Some(code) = err.status_code {
        format!("HTTP {code}")
    } else if err.category == PortErrorCategory::Timeout {
        "request timed out".to_string()
    } else {
        "transient transport error".to_string()
    };
    AiRetryAttemptEvent {
        attempt,
        max_attempts,
        status_code: err.status_code,
        delay_ms,
        retryable: err.is_retryable(),
        message: format!(
            "{provider_id} {reason} (attempt {attempt}/{max_attempts}); retrying in {delay_ms}ms"
        ),
    }
}

pub(crate) fn deadline_exceeded_error(provider_id: &str) -> PortError {
    PortError::new(
        port_error_codes::TIMEOUT,
        PortErrorCategory::Timeout,
        format!("{provider_id} request deadline exceeded"),
        false,
    )
}

pub(crate) fn remaining_budget(
    overall_deadline: Option<Duration>,
    started: Instant,
    provider_id: &str,
) -> Result<Option<Duration>, PortError> {
    let Some(deadline) = overall_deadline else {
        return Ok(None);
    };
    let rem = deadline.saturating_sub(started.elapsed());
    if rem.is_zero() {
        Err(deadline_exceeded_error(provider_id))
    } else {
        Ok(Some(rem))
    }
}

/// Policy configuration driving the shared [`retry_with_cancel`] engine.
pub(crate) struct RetryPolicySpec<'a> {
    pub provider_id: &'a str,
    pub max_attempts: u8,
    pub base_delay: Duration,
    pub max_retry_after: Duration,
    pub overall_deadline: Option<Duration>,
    pub attempt_timeout: Duration,
    pub format_exhausted_for_ai: bool,
    pub observer: Option<&'a dyn AiRetryObserver>,
}

/// Per-attempt failure metadata passed back to [`retry_with_cancel`].
pub(crate) struct AttemptFailure {
    pub error: PortError,
    pub retry_after: Option<Duration>,
    pub base_delay_override: Option<Duration>,
}

impl AttemptFailure {
    pub(crate) fn new(error: PortError, retry_after: Option<Duration>) -> Self {
        Self {
            error,
            retry_after,
            base_delay_override: None,
        }
    }

    #[cfg(feature = "aws-live")]
    pub(crate) fn with_base_delay(mut self, base: Duration) -> Self {
        self.base_delay_override = Some(base);
        self
    }
}

/// Shared bounded retry + cooperative cancellation loop used by AI HTTP, streaming,
/// Bedrock Converse, and AWS Live transports (`S2-5`).
#[cfg(any(feature = "bedrock", feature = "aws-live"))]
pub(crate) async fn retry_with_cancel<T, F, Fut>(
    spec: &RetryPolicySpec<'_>,
    cancel: &dyn CancellationCheck,
    attempt_fn: F,
) -> Result<T, PortError>
where
    F: FnMut(Duration) -> Fut,
    Fut: Future<Output = Result<T, AttemptFailure>>,
{
    retry_with_cancel_from(spec, Instant::now(), cancel, attempt_fn).await
}

/// Variant of [`retry_with_cancel`] sharing a caller-initialized deadline `started` clock.
pub(crate) async fn retry_with_cancel_from<T, F, Fut>(
    spec: &RetryPolicySpec<'_>,
    started: Instant,
    cancel: &dyn CancellationCheck,
    mut attempt_fn: F,
) -> Result<T, PortError>
where
    F: FnMut(Duration) -> Fut,
    Fut: Future<Output = Result<T, AttemptFailure>>,
{
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }
    let _ = remaining_budget(spec.overall_deadline, started, spec.provider_id)?;

    let attempts = spec.max_attempts.max(1);
    let mut attempt = 0u8;
    loop {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let attempt_timeout =
            match remaining_budget(spec.overall_deadline, started, spec.provider_id)? {
                Some(rem) => rem.min(spec.attempt_timeout),
                None => spec.attempt_timeout,
            };
        match attempt_fn(attempt_timeout).await {
            Ok(val) => return Ok(val),
            Err(failure) => {
                let err = failure.error;
                if err.category == PortErrorCategory::Cancelled {
                    return Err(err);
                }
                if err.category == PortErrorCategory::Timeout
                    && remaining_budget(spec.overall_deadline, started, spec.provider_id).is_err()
                {
                    return Err(deadline_exceeded_error(spec.provider_id));
                }
                if err.is_retryable() && attempt + 1 < attempts {
                    let base = failure.base_delay_override.unwrap_or(spec.base_delay);
                    let delay = compute_retry_delay_capped(
                        base,
                        attempt + 1,
                        failure.retry_after,
                        spec.max_retry_after,
                    );
                    if let Some(rem_after) =
                        remaining_budget(spec.overall_deadline, started, spec.provider_id)?
                    {
                        if delay >= rem_after {
                            return Err(deadline_exceeded_error(spec.provider_id));
                        }
                    }
                    if let Some(obs) = spec.observer {
                        obs.on_retry(&build_retry_attempt_event(
                            spec.provider_id,
                            attempt + 1,
                            attempts,
                            &err,
                            delay,
                        ));
                    }
                    sleep_with_cancel(delay, cancel).await?;
                    attempt += 1;
                    continue;
                }
                return Err(if spec.format_exhausted_for_ai && err.is_retryable() {
                    format_retry_exhausted_error(err, attempts)
                } else {
                    err
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderValue, RETRY_AFTER};

    #[test]
    fn retry_after_backoff_and_non_retryable_status_rules() {
        let mut h = HeaderMap::new();
        assert_eq!(parse_retry_after_secs(&h), None);
        h.insert(RETRY_AFTER, HeaderValue::from_static(" 7 "));
        assert_eq!(parse_retry_after_secs(&h), Some(Duration::from_secs(7)));
        h.insert(RETRY_AFTER, HeaderValue::from_static("120"));
        assert_eq!(parse_retry_after_secs(&h), Some(Duration::from_secs(15)));

        let base = Duration::from_millis(DEFAULT_RETRY_BASE_DELAY_MS);
        let cap = Duration::from_secs(MAX_RETRY_AFTER_SECS);
        for (a, s) in [(1, 1), (2, 2), (3, 4), (4, 8)] {
            assert_eq!(
                compute_retry_delay_capped(base, a, None, cap),
                Duration::from_secs(s)
            );
        }
        assert_eq!(
            compute_retry_delay_capped(Duration::ZERO, 1, None, cap),
            Duration::ZERO
        );
        assert_eq!(
            compute_retry_delay_capped(base, 1, Some(Duration::from_secs(30)), cap),
            Duration::from_secs(15)
        );
        for status in [400, 401, 403, 404] {
            assert!(!classify_http_status("openai", status, "body").is_retryable());
        }
        for status in [408, 429, 500, 503] {
            assert!(classify_http_status("openai", status, "body").is_retryable());
        }
    }

    #[test]
    fn retry_event_and_exhausted_error_never_leak_secrets_or_body() {
        let secret = "sk-proj-secret1234567890abcd";
        let err = classify_http_status("openai_compatible", 503, secret);
        let ev = build_retry_attempt_event("openai_compatible", 1, 5, &err, Duration::from_secs(1));
        assert_eq!(ev.attempt, 1);
        assert_eq!(ev.max_attempts, 5);
        assert_eq!(ev.status_code, Some(503));
        assert_eq!(ev.delay_ms, 1000);
        assert!(ev.retryable);
        assert!(!ev.message.contains(secret));
        assert!(!ev.message.contains("REDACTED"));

        let single = format_retry_exhausted_error(err.clone(), 1);
        assert!(!single.message.contains("1/1 attempts"));
        let five = format_retry_exhausted_error(err, 5);
        assert!(five
            .message
            .contains("failed after 5/5 attempts — please switch API key or model"));
        assert!(!five.message.contains(secret));
    }
}
