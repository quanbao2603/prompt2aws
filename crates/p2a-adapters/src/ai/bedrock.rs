//! Feature-gated AWS Bedrock Converse adapter with SigV4 signing (`#[cfg(feature = "bedrock")]`).
//!
//! Enforces DNS-aware SSRF validation (`OutboundNetPolicy`), disabled redirects,
//! bounded response size (`MAX_PROVIDER_RESPONSE_BYTES`), vision image content blocks
//! (`png | jpeg | webp`), SigV4 (`service: "bedrock"`), and `Redactor` error sanitization.

use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_ports::{
    port_error_codes, AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities,
    AiProviderPort, AiRetryObserver, BoxFuture, CancellationCheck, NetworkState, PortError,
    PortErrorCategory, SecretKey, SecretStore, SecretString, TokenUsage,
};
use p2a_security::OutboundNetPolicy;
use serde_json::Value;

use crate::ai::http_transport::{
    build_http_client, get_secret_nonblocking, read_bounded_response_bytes,
    validate_url_with_dns_async, AiHttpConfig,
};
use crate::ai::retry_policy::{
    build_retry_attempt_event, classify_http_status, classify_transport_error, compute_retry_delay,
    format_retry_exhausted_error, parse_retry_after_secs, sleep_with_cancellation,
};
use crate::cloud::sigv4::{
    resolve_aws_credentials_async, sign_aws_request, AwsCredentials, SigV4Request,
};

pub const DEFAULT_BEDROCK_MODEL: &str = "anthropic.claude-3-7-sonnet-20250219-v1:0";
pub const BEDROCK_INVALID_MODEL_ERROR_CODE: &str = "AI_BEDROCK_INVALID_MODEL";

fn bedrock_err(
    code: &'static str,
    cat: PortErrorCategory,
    msg: impl Into<String>,
    retryable: bool,
) -> PortError {
    PortError::new(code, cat, msg, retryable)
}

/// Validates a Bedrock model identifier against `[A-Za-z0-9._:-]+` without path traversal,
/// query/fragment delimiters, slashes, or whitespace.
pub fn validate_bedrock_model_id(model: &str) -> Result<&str, PortError> {
    let valid = !model.is_empty()
        && model != "."
        && model != ".."
        && !model.contains("..")
        && model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'));
    if !valid {
        return Err(bedrock_err(
            BEDROCK_INVALID_MODEL_ERROR_CODE,
            PortErrorCategory::PolicyDenied,
            "InvalidInput: Bedrock model identifier must match [A-Za-z0-9._:-]+ without path traversal",
            false,
        ));
    }
    Ok(model)
}

/// Pure wire request builder for AWS Bedrock Converse API (unit-testable offline).
/// Emits `image` blocks (`png | jpeg | webp`) before the text block when `image_attachments` is non-empty.
pub fn build_bedrock_converse_request_body(
    request: &AiCompletionRequest,
) -> Result<Value, PortError> {
    let mut content = Vec::with_capacity(request.image_attachments.len() + 1);
    for img in &request.image_attachments {
        let norm = img.normalized()?;
        let fmt = match norm.mime_type.as_str() {
            "image/png" => "png",
            "image/jpeg" => "jpeg",
            "image/webp" => "webp",
            other => {
                return Err(PortError::invalid_input(format!(
                    "unsupported Bedrock image mime_type '{other}'"
                )));
            }
        };
        content.push(serde_json::json!({
            "image": { "format": fmt, "source": { "bytes": norm.base64_data } }
        }));
    }
    content.push(serde_json::json!({ "text": request.user_prompt }));

    let mut body = serde_json::json!({
        "messages": [{ "role": "user", "content": content }],
        "inferenceConfig": {
            "maxTokens": request.max_output_tokens.max(1),
            "temperature": f64::from(request.temperature_tenths) / 10.0
        }
    });
    if !request.system_prompt.trim().is_empty() {
        body["system"] = serde_json::json!([{ "text": request.system_prompt }]);
    }
    Ok(body)
}

/// Pure wire response parser for AWS Bedrock Converse API (unit-testable offline).
pub fn parse_bedrock_converse_response_body(
    raw_json: &str,
    request_id: &str,
    model_id: &str,
) -> Result<AiCompletionResponse, PortError> {
    let val: Value = serde_json::from_str(raw_json).map_err(|err| {
        bedrock_err(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("bedrock returned malformed JSON: {err}"),
            false,
        )
    })?;
    let blocks = val
        .pointer("/output/message/content")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            bedrock_err(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                "bedrock response missing output.message.content array",
                false,
            )
        })?;
    let text_parts: Vec<&str> = blocks
        .iter()
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .collect();
    if text_parts.is_empty() {
        return Err(bedrock_err(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            "bedrock response missing text content block",
            false,
        ));
    }
    let usage_val = val.get("usage");
    let u32_field = |k: &str| {
        usage_val
            .and_then(|u| u.get(k))
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let input_tokens = u32_field("inputTokens");
    let output_tokens = u32_field("outputTokens");
    let total_tokens = u32_field("totalTokens")
        .or_else(|| input_tokens.and_then(|i| output_tokens.map(|o| i.saturating_add(o))));
    Ok(AiCompletionResponse {
        provider_id: "bedrock".to_string(),
        model_id: model_id.to_string(),
        request_id: request_id.to_string(),
        content: text_parts.join(""),
        usage: TokenUsage {
            input_tokens,
            output_tokens,
            total_tokens,
        },
    })
}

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

    fn resolve_target_url(&self, model: &str) -> Result<(String, String, String), PortError> {
        let base = self.base_endpoint();
        let url = format!("{base}/model/{model}/converse");
        let validated = self.policy.validate_url(&url).map_err(|err| {
            bedrock_err(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                err.to_string(),
                false,
            )
        })?;

        let default_port = if url.starts_with("https://") { 443 } else { 80 };
        let host_header = if validated.port == default_port {
            validated.host
        } else if validated.host.contains(':') {
            format!("[{}]:{}", validated.host, validated.port)
        } else {
            format!("{}:{}", validated.host, validated.port)
        };
        let canonical_uri = url
            .split_once("://")
            .and_then(|(_, rest)| rest.find('/').map(|i| &rest[i..]))
            .unwrap_or("/")
            .replace(':', "%3A");
        Ok((url, host_header, canonical_uri))
    }

    async fn resolve_credentials(&self) -> Result<AwsCredentials, PortError> {
        let store_secret =
            get_secret_nonblocking(&self.secret_store, SecretKey::bedrock_api_key()).await?;
        if let Some(ref secret) = store_secret {
            if let Some(creds) = parse_secret_store_aws_creds(secret) {
                return Ok(creds);
            }
        }
        match resolve_aws_credentials_async(None).await {
            Ok(creds) => Ok(creds),
            Err(_) if store_secret.is_some() => Err(bedrock_err(
                port_error_codes::AUTH_FAILED,
                PortErrorCategory::Auth,
                "AWS Bedrock requires SigV4 credentials (set AWS_ACCESS_KEY_ID/AWS_SECRET_ACCESS_KEY, ~/.aws/credentials, or ACCESS_KEY_ID:SECRET_ACCESS_KEY in SecretStore)",
                false,
            )),
            Err(_) => Err(PortError::not_configured(
                "AWS Bedrock credentials not configured; set AWS_ACCESS_KEY_ID/AWS_SECRET_ACCESS_KEY, ~/.aws/credentials, or SecretStore bedrock_api_key",
            )),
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

        let (url, host_header, canonical_uri) = self.resolve_target_url(&model)?;
        validate_url_with_dns_async(&self.policy, &url).await?;
        let creds = self.resolve_credentials().await?;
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
        creds: &AwsCredentials,
        url: &str,
        host_header: &str,
        canonical_uri: &str,
        body_bytes: &[u8],
        attempt_timeout: Duration,
        cancel: &dyn CancellationCheck,
    ) -> Result<(u16, String, Option<Duration>), (PortError, Option<Duration>)> {
        let client = self.client.as_ref().map_err(|err| (err.clone(), None))?;
        let signed = sign_aws_request(
            creds,
            &SigV4Request {
                service: "bedrock",
                region: &self.region,
                method: "POST",
                host: host_header,
                canonical_uri,
                canonical_query: "",
                payload: body_bytes,
            },
        );
        let mut rb = client
            .post(url)
            .timeout(attempt_timeout)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .body(body_bytes.to_vec());
        for (k, v) in signed {
            rb = rb.header(k, v);
        }
        let mut resp = tokio::time::timeout(attempt_timeout, rb.send())
            .await
            .map_err(|_| {
                (
                    bedrock_err(
                        port_error_codes::TIMEOUT,
                        PortErrorCategory::Timeout,
                        "bedrock request timed out",
                        true,
                    ),
                    None,
                )
            })?
            .map_err(|e| (classify_transport_error("bedrock", &e), None))?;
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

fn parse_secret_store_aws_creds(secret: &SecretString) -> Option<AwsCredentials> {
    let raw = secret.expose_secret().trim();
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with('{') {
        let v = serde_json::from_str::<Value>(raw).ok()?;
        let pick = |a: &str, b: &str| {
            v.get(a)
                .or_else(|| v.get(b))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        return Some(AwsCredentials {
            access_key_id: pick("access_key_id", "accessKeyId")?.to_string(),
            secret_access_key: SecretString::new(pick("secret_access_key", "secretAccessKey")?),
            session_token: pick("session_token", "sessionToken").map(SecretString::new),
        });
    }

    let mut parts = raw.splitn(3, ':');
    let ak = parts.next()?.trim();
    let sk = parts.next()?.trim();
    let st = parts
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(SecretString::new);
    (!ak.is_empty() && !sk.is_empty()).then(|| AwsCredentials {
        access_key_id: ak.to_string(),
        secret_access_key: SecretString::new(sk),
        session_token: st,
    })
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
}
