//! Feature-gated AWS Bedrock Converse adapter with SigV4 signing (`#[cfg(feature = "bedrock")]`).
//!
//! Enforces DNS-aware SSRF validation (`OutboundNetPolicy`), disabled redirects,
//! bounded response size (`MAX_PROVIDER_RESPONSE_BYTES`), vision image content blocks
//! (`png | jpeg | webp`), SigV4 (`service: "bedrock"`), and `Redactor` error sanitization.

mod payload;
mod sigv4;
mod streaming;

use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiDeltaSink,
    AiProviderCapabilities, AiProviderPort, AiRetryObserver, BoxFuture, CancellationCheck,
    NetworkState, PortError, PortErrorCategory, SecretStore,
};
use p2a_security::OutboundNetPolicy;

use crate::ai::http_transport::{
    build_http_client, read_bounded_response_bytes, send_with_cancel,
    validate_and_get_pooled_client, AiHttpConfig, SendOutcome,
};
use crate::ai::retry_policy::{
    build_retry_attempt_event, classify_http_status, classify_transport_error, compute_retry_delay,
    format_retry_exhausted_error, parse_retry_after_secs, sleep_with_cancellation,
};
use crate::cloud::sigv4::AwsCredentials;

use payload::bedrock_err;
pub use payload::{
    build_bedrock_converse_request_body, parse_bedrock_converse_response_body,
    validate_bedrock_model_id, BEDROCK_INVALID_MODEL_ERROR_CODE, DEFAULT_BEDROCK_MODEL,
};
use sigv4::{resolve_bedrock_credentials, resolve_bedrock_target_url, sign_bedrock_post};

pub struct BedrockAdapter {
    region: String,
    default_model: String,
    secret_store: Arc<dyn SecretStore>,
    endpoint_override: Option<String>,
    policy: OutboundNetPolicy,
    http_cfg: AiHttpConfig,
    client: Result<reqwest::Client, PortError>,
}

impl std::fmt::Debug for BedrockAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BedrockAdapter")
            .field("region", &self.region)
            .field("default_model", &self.default_model)
            .field("has_endpoint_override", &self.endpoint_override.is_some())
            .finish()
    }
}

impl BedrockAdapter {
    pub fn new(
        region: impl Into<String>,
        default_model: Option<String>,
        secret_store: Arc<dyn SecretStore>,
    ) -> Self {
        let http_cfg = AiHttpConfig::default();
        let client = build_http_client(&http_cfg);
        Self {
            region: region.into(),
            default_model: default_model
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_BEDROCK_MODEL.to_string()),
            secret_store,
            endpoint_override: None,
            policy: OutboundNetPolicy::for_aws_live(),
            http_cfg,
            client,
        }
    }

    pub fn with_endpoint_override(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint_override = Some(endpoint.into());
        self
    }

    pub fn with_net_policy(mut self, policy: OutboundNetPolicy) -> Self {
        self.policy = policy;
        self
    }

    pub fn with_http_config(mut self, cfg: AiHttpConfig) -> Self {
        self.client = build_http_client(&cfg);
        self.http_cfg = cfg;
        self
    }

    fn base_endpoint(&self) -> String {
        match &self.endpoint_override {
            Some(ep) => ep.trim().trim_end_matches('/').to_string(),
            None => format!(
                "https://bedrock-runtime.{}.amazonaws.com",
                self.region.trim()
            ),
        }
    }

    async fn execute_converse(
        &self,
        request: AiCompletionRequest,
        cancel: &dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
    ) -> Result<AiCompletionResponse, PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let started = Instant::now();
        let model = validate_bedrock_model_id(
            request
                .model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .unwrap_or(&self.default_model),
        )?
        .to_string();

        let base = self.base_endpoint();
        let (url, host_header, canonical_uri) =
            resolve_bedrock_target_url(&self.policy, &base, &model)?;
        let (_endpoint, pooled_client) = validate_and_get_pooled_client(
            &self.policy,
            &url,
            self.http_cfg.connect_timeout,
            self.http_cfg.total_timeout,
        )
        .await?;
        let _ = &self.client;
        let creds = resolve_bedrock_credentials(&self.secret_store).await?;
        let body_val = build_bedrock_converse_request_body(&request)?;
        let body_bytes = serde_json::to_vec(&body_val).map_err(|err| {
            bedrock_err(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed serializing Bedrock Converse request: {err}"),
                false,
            )
        })?;

        let attempts = self.http_cfg.max_retries.saturating_add(1).clamp(1, 5);
        let mut attempt = 0u8;
        loop {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let remaining = self
                .http_cfg
                .overall_deadline
                .saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(bedrock_err(
                    port_error_codes::TIMEOUT,
                    PortErrorCategory::Timeout,
                    "bedrock request deadline exceeded",
                    false,
                ));
            }
            let attempt_timeout = remaining.min(self.http_cfg.total_timeout);
            let res = self
                .send_once(
                    &pooled_client,
                    &creds,
                    &url,
                    &host_header,
                    &canonical_uri,
                    &body_bytes,
                    attempt_timeout,
                    cancel,
                )
                .await;
            let (err, retry_after) = match res {
                Ok((status, text, _)) if (200..300).contains(&status) => {
                    return parse_bedrock_converse_response_body(
                        &text,
                        &request.request_id,
                        &model,
                    );
                }
                Ok((status, text, ra)) => (classify_http_status("bedrock", status, &text), ra),
                Err(pair) => pair,
            };
            if err.is_retryable() && attempt + 1 < attempts {
                let delay =
                    compute_retry_delay(self.http_cfg.retry_base_delay, attempt + 1, retry_after);
                let rem_after = self
                    .http_cfg
                    .overall_deadline
                    .saturating_sub(started.elapsed());
                if delay >= rem_after {
                    return Err(bedrock_err(
                        port_error_codes::TIMEOUT,
                        PortErrorCategory::Timeout,
                        "bedrock request deadline exceeded",
                        false,
                    ));
                }
                if let Some(obs) = observer.as_deref() {
                    obs.on_retry(&build_retry_attempt_event(
                        "bedrock",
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

    #[allow(clippy::too_many_arguments)]
    async fn send_once(
        &self,
        client: &reqwest::Client,
        creds: &AwsCredentials,
        url: &str,
        host_header: &str,
        canonical_uri: &str,
        body_bytes: &[u8],
        attempt_timeout: Duration,
        cancel: &dyn CancellationCheck,
    ) -> Result<(u16, String, Option<Duration>), (PortError, Option<Duration>)> {
        let signed = sign_bedrock_post(creds, &self.region, host_header, canonical_uri, body_bytes);
        let mut rb = client
            .post(url)
            .timeout(attempt_timeout)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .body(body_bytes.to_vec());
        for (k, v) in signed {
            rb = rb.header(k, v);
        }
        let mut resp = match send_with_cancel(rb, attempt_timeout, cancel).await {
            SendOutcome::Response(r) => r,
            SendOutcome::Cancelled => return Err((PortError::cancelled(), None)),
            SendOutcome::Transport(e) => {
                return Err((classify_transport_error("bedrock", &e), None))
            }
            SendOutcome::TimedOut => {
                return Err((
                    bedrock_err(
                        port_error_codes::TIMEOUT,
                        PortErrorCategory::Timeout,
                        "bedrock request timed out",
                        true,
                    ),
                    None,
                ))
            }
        };
        let status = resp.status().as_u16();
        let retry_after = parse_retry_after_secs(resp.headers());
        let raw_bytes = tokio::time::timeout(
            attempt_timeout,
            read_bounded_response_bytes(
                "bedrock",
                &mut resp,
                self.http_cfg.max_response_bytes,
                cancel,
            ),
        )
        .await
        .map_err(|_| {
            (
                bedrock_err(
                    port_error_codes::TIMEOUT,
                    PortErrorCategory::Timeout,
                    "bedrock request timed out",
                    true,
                ),
                retry_after,
            )
        })?
        .map_err(|err| (err, retry_after))?;
        let text = String::from_utf8(raw_bytes).map_err(|_| {
            (
                bedrock_err(
                    port_error_codes::INVALID_RESPONSE,
                    PortErrorCategory::InvalidResponse,
                    "bedrock returned non-UTF-8 response body",
                    false,
                ),
                None,
            )
        })?;
        Ok((status, text, retry_after))
    }
}

impl AiProviderPort for BedrockAdapter {
    fn provider_id(&self) -> &str {
        "bedrock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "bedrock".to_string(),
            model_id: self.default_model.clone(),
            supports_structured_json: true,
            supports_vision: true,
            supports_tool_calls: true,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 8192,
            network_state: NetworkState::OnlineRequired,
            data_residency: format!("aws-bedrock:{}", self.region),
        }
    }

    fn complete_structured<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        self.complete_structured_with_observer(request, cancel, None)
    }

    fn complete_structured_with_observer<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move { self.execute_converse(request, cancel, observer).await })
    }

    fn complete_structured_streaming<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
        delta_sink: Option<Arc<dyn AiDeltaSink>>,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            match delta_sink {
                Some(sink) => {
                    self.execute_converse_streaming(request, cancel, observer, sink)
                        .await
                }
                None => self.execute_converse(request, cancel, observer).await,
            }
        })
    }
}
