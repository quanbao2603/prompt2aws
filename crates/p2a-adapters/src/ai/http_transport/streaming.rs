//! Cooperative, bounded HTTP streaming POST helpers (`CORE-P2-1`).

use std::time::{Duration, Instant};

use p2a_ports::{
    port_error_codes, AiRetryObserver, CancellationCheck, PortError, PortErrorCategory,
};
use p2a_security::Redactor;
use reqwest::header::HeaderMap;
use reqwest::Method;

use crate::ai::retry_policy::{
    build_retry_attempt_event, classify_http_status, classify_transport_error, compute_retry_delay,
    format_retry_exhausted_error, parse_retry_after_secs,
};

use super::client_builder::validate_and_get_pooled_client;
use super::retry_policy::{
    read_bounded_response_bytes, send_with_cancel, sleep_with_cancel, wait_cancelled, SendOutcome,
};
use super::{AiHttpConfig, BoundedJsonPost};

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

fn timeout_err(provider_id: &str) -> PortError {
    PortError::new(
        port_error_codes::TIMEOUT,
        PortErrorCategory::Timeout,
        format!("{provider_id} request timed out"),
        true,
    )
}

/// Streams a UTF-8 line-delimited response (SSE or NDJSON) enforcing `max_response_bytes`,
/// overall deadline, and cooperative `tokio::select!` cancellation.
pub(crate) async fn post_json_streaming_lines<F>(
    req: BoundedJsonPost<'_>,
    cancel: &dyn CancellationCheck,
    observer: Option<&dyn AiRetryObserver>,
    mut on_line: F,
) -> Result<(), PortError>
where
    F: FnMut(&str) -> Result<(), PortError>,
{
    let _ = req.client;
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

    let attempts = req.cfg.max_retries.saturating_add(1).min(5);
    let mut attempt = 0u8;
    let mut resp = loop {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let remaining = remaining_budget(req.cfg, started, req.provider_id)?;
        let attempt_timeout = remaining.min(req.cfg.total_timeout);
        let rb = pooled_client
            .request(Method::POST, req.url)
            .headers(req.headers.clone())
            .timeout(attempt_timeout)
            .json(req.body);
        let outcome = send_with_cancel(rb, attempt_timeout, cancel).await;
        let (err, retry_after) = match outcome {
            SendOutcome::Response(mut r) => {
                let status = r.status().as_u16();
                if (200..300).contains(&status) {
                    break r;
                }
                let ra = parse_retry_after_secs(r.headers());
                let body_rem = remaining_budget(req.cfg, started, req.provider_id)?;
                let buf = match tokio::time::timeout(
                    body_rem.min(req.cfg.total_timeout),
                    read_bounded_response_bytes(
                        req.provider_id,
                        &mut r,
                        req.cfg.max_response_bytes,
                        cancel,
                    ),
                )
                .await
                {
                    Ok(Ok(b)) => b,
                    Ok(Err(e)) => return Err(e),
                    Err(_) => return Err(timeout_err(req.provider_id)),
                };
                let text = String::from_utf8_lossy(&buf);
                (classify_http_status(req.provider_id, status, &text), ra)
            }
            SendOutcome::Cancelled => return Err(PortError::cancelled()),
            SendOutcome::Transport(e) => (classify_transport_error(req.provider_id, &e), None),
            SendOutcome::TimedOut => (timeout_err(req.provider_id), None),
        };

        if err.category == PortErrorCategory::Cancelled {
            return Err(err);
        }
        if err.category == PortErrorCategory::Timeout
            && remaining_budget(req.cfg, started, req.provider_id).is_err()
        {
            return Err(deadline_exceeded_error(req.provider_id));
        }
        if err.is_retryable() && attempt + 1 < attempts {
            let delay = compute_retry_delay(req.cfg.retry_base_delay, attempt + 1, retry_after);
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
    };

    read_streaming_lines(
        req.provider_id,
        &mut resp,
        req.cfg,
        started,
        cancel,
        &mut on_line,
    )
    .await
}

pub(crate) async fn read_streaming_lines<F>(
    provider_id: &str,
    resp: &mut reqwest::Response,
    cfg: &AiHttpConfig,
    started: Instant,
    cancel: &dyn CancellationCheck,
    on_line: &mut F,
) -> Result<(), PortError>
where
    F: FnMut(&str) -> Result<(), PortError>,
{
    let mut total_bytes = 0usize;
    let mut line_buf: Vec<u8> = Vec::new();
    loop {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let body_rem = remaining_budget(cfg, started, provider_id)?;
        let chunk_opt = tokio::select! {
            biased;
            _ = wait_cancelled(cancel) => return Err(PortError::cancelled()),
            res = tokio::time::timeout(body_rem.min(cfg.total_timeout), resp.chunk()) => match res {
                Ok(Ok(opt)) => opt,
                Ok(Err(err)) => {
                    let (msg, _) = Redactor::new().redact_text(&err.to_string());
                    return Err(PortError::new(
                        port_error_codes::NETWORK_ERROR,
                        PortErrorCategory::Network,
                        format!("{provider_id} failed reading stream chunk: {msg}"),
                        true,
                    ));
                }
                Err(_) => return Err(timeout_err(provider_id)),
            }
        };
        let Some(chunk) = chunk_opt else {
            break;
        };
        total_bytes = total_bytes.saturating_add(chunk.len());
        if total_bytes > cfg.max_response_bytes {
            return Err(PortError::new(
                port_error_codes::SIZE_LIMIT,
                PortErrorCategory::SizeLimit,
                format!(
                    "{provider_id} stream exceeded max budget of {} bytes",
                    cfg.max_response_bytes
                ),
                false,
            ));
        }
        line_buf.extend_from_slice(&chunk);
        drain_complete_lines(provider_id, &mut line_buf, on_line)?;
    }
    if !line_buf.is_empty() {
        let line = decode_utf8_line(provider_id, &line_buf)?;
        on_line(line.trim_end_matches('\r'))?;
    }
    Ok(())
}

fn drain_complete_lines<F>(
    provider_id: &str,
    buf: &mut Vec<u8>,
    on_line: &mut F,
) -> Result<(), PortError>
where
    F: FnMut(&str) -> Result<(), PortError>,
{
    let mut start = 0usize;
    while let Some(rel_pos) = buf[start..].iter().position(|&b| b == b'\n') {
        let end = start + rel_pos;
        let line = decode_utf8_line(provider_id, &buf[start..end])?;
        on_line(line.trim_end_matches('\r'))?;
        start = end + 1;
    }
    if start > 0 {
        buf.drain(..start);
    }
    Ok(())
}

fn decode_utf8_line<'a>(provider_id: &str, bytes: &'a [u8]) -> Result<&'a str, PortError> {
    std::str::from_utf8(bytes).map_err(|_| {
        PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("{provider_id} returned non-UTF-8 stream line"),
            false,
        )
    })
}

/// Streams raw binary chunks (e.g. AWS Bedrock `eventstream`) with bounded byte cap and cancellation.
#[cfg(feature = "bedrock")]
pub(crate) async fn read_streaming_binary_chunks<F>(
    provider_id: &str,
    resp: &mut reqwest::Response,
    cfg: &AiHttpConfig,
    started: Instant,
    cancel: &dyn CancellationCheck,
    on_chunk: &mut F,
) -> Result<(), PortError>
where
    F: FnMut(&[u8]) -> Result<(), PortError>,
{
    let mut total_bytes = 0usize;
    loop {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let body_rem = remaining_budget(cfg, started, provider_id)?;
        let chunk_opt = tokio::select! {
            biased;
            _ = wait_cancelled(cancel) => return Err(PortError::cancelled()),
            res = tokio::time::timeout(body_rem.min(cfg.total_timeout), resp.chunk()) => match res {
                Ok(Ok(opt)) => opt,
                Ok(Err(err)) => {
                    let (msg, _) = Redactor::new().redact_text(&err.to_string());
                    return Err(PortError::new(
                        port_error_codes::NETWORK_ERROR,
                        PortErrorCategory::Network,
                        format!("{provider_id} failed reading stream chunk: {msg}"),
                        true,
                    ));
                }
                Err(_) => return Err(timeout_err(provider_id)),
            }
        };
        let Some(chunk) = chunk_opt else {
            break;
        };
        total_bytes = total_bytes.saturating_add(chunk.len());
        if total_bytes > cfg.max_response_bytes {
            return Err(PortError::new(
                port_error_codes::SIZE_LIMIT,
                PortErrorCategory::SizeLimit,
                format!(
                    "{provider_id} stream exceeded max budget of {} bytes",
                    cfg.max_response_bytes
                ),
                false,
            ));
        }
        on_chunk(&chunk)?;
    }
    Ok(())
}

/// Ensures `headers` accepts SSE/streaming responses cleanly without breaking JSON servers.
pub(crate) fn with_sse_accept_header(mut headers: HeaderMap) -> HeaderMap {
    headers.insert(
        reqwest::header::ACCEPT,
        reqwest::header::HeaderValue::from_static("text/event-stream, application/json"),
    );
    headers
}
