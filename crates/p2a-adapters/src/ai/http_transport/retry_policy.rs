//! Bounded HTTP execution, cooperative `tokio::select!` cancellation, and streaming body cap.

use std::time::{Duration, Instant};

use p2a_ports::{
    port_error_codes, AiRetryObserver, CancellationCheck, PortError, PortErrorCategory,
};
use p2a_security::Redactor;

use crate::ai::retry_policy::{
    build_retry_attempt_event, classify_http_status, classify_transport_error, compute_retry_delay,
    format_retry_exhausted_error, parse_retry_after_secs,
};

use super::client_builder::validate_and_get_pooled_client;
use super::{AiHttpConfig, BoundedHttpRequest};

const CANCEL_SELECT_POLL_MS: u64 = 25;

pub(crate) async fn wait_cancelled(cancel: &dyn CancellationCheck) {
    while !cancel.is_cancelled() {
        tokio::time::sleep(Duration::from_millis(CANCEL_SELECT_POLL_MS)).await;
    }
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
    let mut resp = match send_with_cancel(rb, attempt_timeout, cancel).await {
        SendOutcome::Response(r) => r,
        SendOutcome::Cancelled => return (Err(PortError::cancelled()), None),
        SendOutcome::Transport(err) => {
            return (Err(classify_transport_error(req.provider_id, &err)), None)
        }
        SendOutcome::TimedOut => return (Err(timeout_err()), None),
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

pub(super) async fn execute_bounded_request(
    req: BoundedHttpRequest<'_>,
    cancel: &dyn CancellationCheck,
    observer: Option<&dyn AiRetryObserver>,
) -> Result<String, PortError> {
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }
    let started = Instant::now();
    let _ = remaining_budget(req.cfg, started, req.provider_id)?;
    let (_endpoint, pooled_client) = validate_and_get_pooled_client(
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
            &pooled_client,
            remaining.min(req.cfg.total_timeout),
            started,
            cancel,
        )
        .await;
        match res {
            Ok(text) => return Ok(text),
            Err(err) => {
                if err.category == PortErrorCategory::Cancelled {
                    return Err(err);
                }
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
                    sleep_with_cancel(delay, cancel).await?;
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
