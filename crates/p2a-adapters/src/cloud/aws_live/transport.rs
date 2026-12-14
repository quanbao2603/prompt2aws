//! Shared DNS-pinned, SigV4-signed, streaming-bounded AWS HTTP transport with
//! cancellable backoff retries for HTTP `429`/throttling and `5xx` responses.

use std::time::Duration;

use p2a_ports::{port_error_codes, CancellationCheck, PortError, PortErrorCategory};
use reqwest::Method;
use serde_json::Value;

use crate::ai::http_transport::{
    read_bounded_response_bytes, send_with_cancel, validate_and_get_pooled_client, SendOutcome,
};
use crate::ai::retry_policy::{parse_retry_after_secs, sleep_with_cancellation};
use crate::cloud::sigv4::{sign_aws_request, AwsCredentials, SigV4Request};

use super::client::{
    classify_aws_http_status, redact_reqwest_error, scrub_port_error_credentials, AwsLiveConfig,
    AWS_MAX_RETRY_AFTER_SECS, MAX_THROTTLE_ATTEMPTS, PER_REQUEST_TIMEOUT,
};

/// Parameters for a signed, DNS-pinned, bounded AWS HTTP call.
pub(super) struct SignedAwsHttpCall<'a> {
    pub service: &'a str,
    pub sigv4_service: &'a str,
    pub sigv4_region: &'a str,
    pub action: &'a str,
    pub method: Method,
    pub url: String,
    pub host: String,
    pub canonical_uri: String,
    pub canonical_query: String,
    pub extra_headers: &'a [(&'a str, &'a str)],
    pub payload: Vec<u8>,
}

/// Parameters for a signed AWS JSON-1.1 RPC POST call (CloudWatch Logs / Pricing).
pub(super) struct AwsJsonPostSpec<'a> {
    pub service: &'a str,
    pub action: &'a str,
    pub region: &'a str,
    pub default_host: &'a str,
    pub override_path: &'a str,
    pub amz_target: &'a str,
    pub invalid_json_label: &'a str,
    pub payload: String,
}

/// Executes a DNS-pinned, SigV4-signed, streaming-bounded AWS HTTP call with
/// cancellable retry backoff on HTTP `429`/throttling, `5xx`, and transport errors.
pub(super) async fn execute_signed_aws_http(
    config: &AwsLiveConfig,
    creds: &AwsCredentials,
    call: &SignedAwsHttpCall<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<u8>, PortError> {
    let (_endpoint, pooled_client) = validate_and_get_pooled_client(
        &config.net_policy,
        &call.url,
        Duration::from_secs(5),
        PER_REQUEST_TIMEOUT,
    )
    .await
    .map_err(|e| scrub_port_error_credentials(e, creds))?;
    let context = format!("AWS {}:{}", call.service, call.action);
    let mut last_err = PortError::new(
        port_error_codes::NETWORK_ERROR,
        PortErrorCategory::Network,
        "request failed",
        true,
    );

    for attempt in 0..MAX_THROTTLE_ATTEMPTS {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let signed = sign_aws_request(
            creds,
            &SigV4Request {
                service: call.sigv4_service,
                region: call.sigv4_region,
                method: call.method.as_str(),
                host: &call.host,
                canonical_uri: &call.canonical_uri,
                canonical_query: &call.canonical_query,
                payload: &call.payload,
            },
        );
        let mut rb = pooled_client
            .request(call.method.clone(), &call.url)
            .body(call.payload.clone());
        for &(k, v) in call.extra_headers {
            rb = rb.header(k, v);
        }
        for (k, v) in signed {
            rb = rb.header(k, v);
        }

        let mut resp = match send_with_cancel(rb, PER_REQUEST_TIMEOUT, cancel).await {
            SendOutcome::Response(r) => r,
            SendOutcome::Cancelled => return Err(PortError::cancelled()),
            SendOutcome::TimedOut => {
                last_err = PortError::new(
                    port_error_codes::TIMEOUT,
                    PortErrorCategory::Timeout,
                    format!("{context} request timed out"),
                    true,
                );
                if attempt + 1 < MAX_THROTTLE_ATTEMPTS {
                    let delay = Duration::from_millis(25 * (1u64 << attempt));
                    sleep_with_cancellation(delay, cancel).await?;
                    continue;
                }
                return Err(last_err);
            }
            SendOutcome::Transport(e) => {
                last_err = scrub_port_error_credentials(redact_reqwest_error(&context, &e), creds);
                if attempt + 1 < MAX_THROTTLE_ATTEMPTS {
                    let delay = Duration::from_millis(25 * (1u64 << attempt));
                    sleep_with_cancellation(delay, cancel).await?;
                    continue;
                }
                return Err(last_err);
            }
        };

        let status = resp.status().as_u16();
        let retry_after = parse_retry_after_secs(resp.headers())
            .map(|d| d.min(Duration::from_secs(AWS_MAX_RETRY_AFTER_SECS)));
        let bytes = read_bounded_response_bytes(&context, &mut resp, config.max_body_bytes, cancel)
            .await
            .map_err(|e| scrub_port_error_credentials(e, creds))?;
        if !(200..300).contains(&status) {
            let err = scrub_port_error_credentials(
                classify_aws_http_status(call.service, call.action, status, &bytes),
                creds,
            );
            if err.is_retryable() && attempt + 1 < MAX_THROTTLE_ATTEMPTS {
                let base = Duration::from_millis(30 * (1u64 << attempt));
                let delay = retry_after.map_or(base, |ra| base.max(ra));
                last_err = err;
                sleep_with_cancellation(delay, cancel).await?;
                continue;
            }
            return Err(err);
        }
        return Ok(bytes);
    }
    Err(last_err)
}

/// Executes a DNS-checked, SigV4-signed, streaming-bounded AWS JSON-1.1 POST request.
pub(super) async fn execute_aws_json_post(
    config: &AwsLiveConfig,
    client: &reqwest::Client,
    creds: &AwsCredentials,
    spec: AwsJsonPostSpec<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    let _ = client;
    let (url, host, path) = config.resolve_target(spec.default_host, spec.override_path, None)?;
    let bytes = execute_signed_aws_http(
        config,
        creds,
        &SignedAwsHttpCall {
            service: spec.service,
            sigv4_service: spec.service,
            sigv4_region: spec.region,
            action: spec.action,
            method: Method::POST,
            url,
            host,
            canonical_uri: path,
            canonical_query: String::new(),
            extra_headers: &[
                ("Content-Type", "application/x-amz-json-1.1"),
                ("X-Amz-Target", spec.amz_target),
            ],
            payload: spec.payload.into_bytes(),
        },
        cancel,
    )
    .await?;

    serde_json::from_slice(&bytes).map_err(|e| {
        scrub_port_error_credentials(
            PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                format!("{} returned invalid JSON: {e}", spec.invalid_json_label),
                false,
            ),
            creds,
        )
    })
}
