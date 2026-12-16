//! Feature-gated AWS Bedrock Converse adapter with SigV4 signing (`#[cfg(feature = "bedrock")]`).
//!
//! Enforces DNS-aware SSRF validation (`OutboundNetPolicy`), disabled redirects,
//! bounded response size (`MAX_PROVIDER_RESPONSE_BYTES`), vision image content blocks
//! (`png | jpeg | webp`), SigV4 (`service: "bedrock"`), and `Redactor` error sanitization.

mod payload;
mod sigv4;
mod streaming;

use std::sync::Arc;
use std::time::Duration;

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiExecutionHooks,
    AiProviderCapabilities, AiProviderPort, AiRetryObserver, BoxFuture, CancellationCheck,
    NetworkState, PortError, PortErrorCategory, SecretReader,
};
use p2a_security::OutboundNetPolicy;

use crate::ai::capabilities::{model_supports_bedrock_vision, normalize_request_images};
use crate::shared::aws_sigv4::AwsCredentials;
use crate::shared::http_transport::{
    read_bounded_response_bytes, send_with_cancel, validate_and_get_pooled_client, AiHttpConfig,
    SendOutcome,
};
use crate::shared::retry_policy::{
    classify_http_status, classify_transport_error, parse_retry_after_secs, retry_with_cancel,
    AttemptFailure, RetryPolicySpec, MAX_RETRY_AFTER_SECS,
};

use payload::bedrock_err;
pub use payload::{
    build_bedrock_converse_request_body, parse_bedrock_converse_response_body,
    validate_bedrock_model_id, BEDROCK_INVALID_MODEL_ERROR_CODE, DEFAULT_BEDROCK_MODEL,
};
use sigv4::{resolve_bedrock_credentials, resolve_bedrock_target_url, sign_bedrock_post};

pub struct BedrockAdapter {
    region: String,
    default_model: String,
    secret_store: Arc<dyn SecretReader>,
    endpoint_override: Option<String>,
    policy: OutboundNetPolicy,
    http_cfg: AiHttpConfig,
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
        secret_store: Arc<dyn SecretReader>,
    ) -> Result<Self, PortError> {
        let region_raw = region.into();
        let region = region_raw.trim().to_string();
        if region.is_empty()
            || !region
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(PortError::invalid_input(
                "Bedrock region must be a non-empty ASCII region identifier (e.g. us-east-1)",
            ));
        }
        let model = default_model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_BEDROCK_MODEL.to_string());
        validate_bedrock_model_id(&model)?;
        let policy = OutboundNetPolicy::for_aws_live();
        let default_endpoint = format!("https://bedrock-runtime.{region}.amazonaws.com");
        policy
            .validate_url(&default_endpoint)
            .map_err(|err| PortError::policy_denied(err.to_string()))?;
        let http_cfg = AiHttpConfig::default();
        Ok(Self {
            region,
            default_model: model,
            secret_store,
            endpoint_override: None,
            policy,
            http_cfg,
        })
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

        let post = BedrockSignedPost {
            creds: &creds,
            url: &url,
            host_header: &host_header,
            canonical_uri: &canonical_uri,
            body_bytes: &body_bytes,
            request_id: &request.request_id,
            model: &model,
        };
        let spec = RetryPolicySpec {
            provider_id: "bedrock",
            max_attempts: self.http_cfg.max_retries.saturating_add(1).clamp(1, 5),
            base_delay: self.http_cfg.retry_base_delay,
            max_retry_after: Duration::from_secs(MAX_RETRY_AFTER_SECS),
            overall_deadline: Some(self.http_cfg.overall_deadline),
            attempt_timeout: self.http_cfg.total_timeout,
            format_exhausted_for_ai: true,
            observer: observer.as_deref(),
        };
        retry_with_cancel(&spec, cancel, |attempt_timeout| {
            self.send_once(&pooled_client, &post, attempt_timeout, cancel)
        })
        .await
    }

    async fn send_once(
        &self,
        client: &reqwest::Client,
        post: &BedrockSignedPost<'_>,
        attempt_timeout: Duration,
        cancel: &dyn CancellationCheck,
    ) -> Result<AiCompletionResponse, AttemptFailure> {
        let signed = sign_bedrock_post(
            post.creds,
            &self.region,
            post.host_header,
            post.canonical_uri,
            post.body_bytes,
        );
        let mut rb = client
            .post(post.url)
            .timeout(attempt_timeout)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .body(post.body_bytes.to_vec());
        for (k, v) in signed {
            rb = rb.header(k, v);
        }
        let mut resp = match send_with_cancel(rb, attempt_timeout, cancel).await {
            SendOutcome::Response(r) => r,
            SendOutcome::Cancelled => {
                return Err(AttemptFailure::new(PortError::cancelled(), None))
            }
            SendOutcome::Transport(e) => {
                return Err(AttemptFailure::new(
                    classify_transport_error("bedrock", &e),
                    None,
                ))
            }
            SendOutcome::TimedOut => {
                return Err(AttemptFailure::new(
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
            AttemptFailure::new(
                bedrock_err(
                    port_error_codes::TIMEOUT,
                    PortErrorCategory::Timeout,
                    "bedrock request timed out",
                    true,
                ),
                retry_after,
            )
        })?
        .map_err(|err| AttemptFailure::new(err, retry_after))?;
        let text = String::from_utf8(raw_bytes).map_err(|_| {
            AttemptFailure::new(
                bedrock_err(
                    port_error_codes::INVALID_RESPONSE,
                    PortErrorCategory::InvalidResponse,
                    "bedrock returned non-UTF-8 response body",
                    false,
                ),
                None,
            )
        })?;
        if (200..300).contains(&status) {
            parse_bedrock_converse_response_body(&text, post.request_id, post.model)
                .map_err(|err| AttemptFailure::new(err, None))
        } else {
            Err(AttemptFailure::new(
                classify_http_status("bedrock", status, &text),
                retry_after,
            ))
        }
    }
}

struct BedrockSignedPost<'a> {
    creds: &'a AwsCredentials,
    url: &'a str,
    host_header: &'a str,
    canonical_uri: &'a str,
    body_bytes: &'a [u8],
    request_id: &'a str,
    model: &'a str,
}

impl AiProviderPort for BedrockAdapter {
    fn provider_id(&self) -> &str {
        "bedrock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "bedrock".to_string(),
            model_id: self.default_model.clone(),
            supports_structured_json: false,
            supports_vision: model_supports_bedrock_vision(&self.default_model),
            supports_tool_calls: true,
            supports_streaming: true,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 8192,
            network_state: NetworkState::OnlineRequired,
            data_residency: format!("aws-bedrock:{}", self.region),
        }
    }

    fn complete<'a>(
        &'a self,
        mut request: AiCompletionRequest,
        hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        let observer = hooks.observer;
        let delta_sink = hooks.delta_sink;
        Box::pin(async move {
            normalize_request_images(&mut request)?;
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
