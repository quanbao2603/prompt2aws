//! Shared DNS-pinned, SigV4-signed, streaming-bounded AWS HTTP transport with
//! cancellable backoff retries for HTTP `429`/throttling and `5xx` responses.

use std::time::Duration;

use p2a_ports::{port_error_codes, CancellationCheck, PortError, PortErrorCategory};
use reqwest::Method;
use serde_json::Value;

use crate::shared::aws_sigv4::{sign_aws_request, AwsCredentials, SigV4Request};
use crate::shared::http_transport::{
    read_bounded_response_bytes, send_with_cancel, validate_and_get_pooled_client, SendOutcome,
};
use crate::shared::retry_policy::{
    parse_retry_after_secs, retry_with_cancel, AttemptFailure, RetryPolicySpec,
};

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

/// Parameters for a pre-resolved, signed AWS JSON-1.1 RPC POST call (CloudWatch Logs / Pricing).
pub(super) struct AwsJsonPostSpec<'a> {
    pub service: &'a str,
    pub action: &'a str,
    pub region: &'a str,
    pub url: String,
    pub host: String,
    pub canonical_uri: String,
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
    let spec = RetryPolicySpec {
        provider_id: &context,
        max_attempts: MAX_THROTTLE_ATTEMPTS as u8,
        base_delay: Duration::from_millis(30),
        max_retry_after: Duration::from_secs(AWS_MAX_RETRY_AFTER_SECS),
        overall_deadline: None,
        attempt_timeout: PER_REQUEST_TIMEOUT,
        format_exhausted_for_ai: false,
        observer: None,
    };

    retry_with_cancel(&spec, cancel, |attempt_timeout| {
        let client = &pooled_client;
        let ctx_label = &context;
        async move {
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
            let mut rb = client
                .request(call.method.clone(), &call.url)
                .body(call.payload.clone());
            for &(k, v) in call.extra_headers {
                rb = rb.header(k, v);
            }
            for (k, v) in signed {
                rb = rb.header(k, v);
            }

            let mut resp = match send_with_cancel(rb, attempt_timeout, cancel).await {
                SendOutcome::Response(r) => r,
                SendOutcome::Cancelled => {
                    return Err(AttemptFailure::new(PortError::cancelled(), None));
                }
                SendOutcome::TimedOut => {
                    return Err(AttemptFailure::new(
                        PortError::new(
                            port_error_codes::TIMEOUT,
                            PortErrorCategory::Timeout,
                            format!("{ctx_label} request timed out"),
                            true,
                        ),
                        None,
                    )
                    .with_base_delay(Duration::from_millis(25)));
                }
                SendOutcome::Transport(e) => {
                    let err =
                        scrub_port_error_credentials(redact_reqwest_error(ctx_label, &e), creds);
                    return Err(
                        AttemptFailure::new(err, None).with_base_delay(Duration::from_millis(25))
                    );
                }
            };

            let status = resp.status().as_u16();
            let retry_after = parse_retry_after_secs(resp.headers())
                .map(|d| d.min(Duration::from_secs(AWS_MAX_RETRY_AFTER_SECS)));
            let bytes =
                read_bounded_response_bytes(ctx_label, &mut resp, config.max_body_bytes, cancel)
                    .await
                    .map_err(|e| {
                        AttemptFailure::new(scrub_port_error_credentials(e, creds), retry_after)
                    })?;
            if !(200..300).contains(&status) {
                let err = scrub_port_error_credentials(
                    classify_aws_http_status(call.service, call.action, status, &bytes),
                    creds,
                );
                return Err(AttemptFailure::new(err, retry_after));
            }
            Ok(bytes)
        }
    })
    .await
}

/// Executes a pre-resolved, SigV4-signed, streaming-bounded AWS JSON-1.1 POST request.
pub(super) async fn execute_aws_json_post(
    config: &AwsLiveConfig,
    creds: &AwsCredentials,
    spec: AwsJsonPostSpec<'_>,
    cancel: &dyn CancellationCheck,
) -> Result<Value, PortError> {
    let bytes = execute_signed_aws_http(
        config,
        creds,
        &SignedAwsHttpCall {
            service: spec.service,
            sigv4_service: spec.service,
            sigv4_region: spec.region,
            action: spec.action,
            method: Method::POST,
            url: spec.url,
            host: spec.host,
            canonical_uri: spec.canonical_uri,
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
