//! Shared AWS Live configuration, pooled HTTP client helpers, URL/SSRF validation,
//! SigV4 JSON-RPC transport, percent-encoding, and redacted HTTP error classification.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use p2a_ports::{port_error_codes, CancellationCheck, PortError, PortErrorCategory};
use p2a_security::{OutboundNetPolicy, Redactor};
use serde_json::Value;

use crate::ai::http_transport::{
    build_http_client, read_bounded_response_bytes, validate_and_build_pinned_client, AiHttpConfig,
};
use crate::cloud::sigv4::{
    resolve_aws_credentials_async, sign_aws_request, AwsCredentials, SigV4Request,
};

pub(super) const PER_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const TOTAL_SCAN_TIMEOUT: Duration = Duration::from_secs(120);
pub(super) const MAX_THROTTLE_ATTEMPTS: usize = 3;
pub const MAX_HTTP_BODY_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct AwsLiveConfig {
    pub region: String,
    pub profile: Option<String>,
    /// Optional loopback/custom endpoint override (used in offline wire tests and MiniStack).
    pub endpoint_override: Option<String>,
    /// Optional explicit credentials override (used only in tests; production reads env/profile).
    pub credentials_override: Option<AwsCredentials>,
    /// Outbound SSRF policy governing AWS and optional loopback endpoints (`P0-5`, `P2-2`).
    pub net_policy: OutboundNetPolicy,
    /// Hard streaming response byte budget across Discovery, Logs, and Pricing (`P1-6`).
    pub max_body_bytes: usize,
}

impl AwsLiveConfig {
    pub fn new(region: impl Into<String>, profile: Option<String>) -> Self {
        Self {
            region: region.into(),
            profile,
            endpoint_override: None,
            credentials_override: None,
            net_policy: OutboundNetPolicy::for_aws_live(),
            max_body_bytes: MAX_HTTP_BODY_BYTES,
        }
    }

    pub fn with_endpoint_override(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint_override = Some(endpoint.into());
        self
    }

    pub fn with_test_credentials(mut self, creds: AwsCredentials) -> Self {
        self.credentials_override = Some(creds);
        self
    }

    /// Overrides the outbound SSRF policy (e.g. `OutboundNetPolicy::for_loopback_test(port)`
    /// for offline wire tests or `OutboundNetPolicy::for_aws_live_with_loopback_ports(...)`).
    pub fn with_net_policy(mut self, policy: OutboundNetPolicy) -> Self {
        self.net_policy = policy;
        self
    }

    /// Overrides the maximum streaming response body cap (capped at `MAX_HTTP_BODY_BYTES`).
    pub fn with_max_body_bytes(mut self, max_bytes: usize) -> Self {
        self.max_body_bytes = max_bytes.clamp(64, MAX_HTTP_BODY_BYTES);
        self
    }

    pub(super) async fn resolve_creds_async(&self) -> Result<AwsCredentials, PortError> {
        if let Some(ref c) = self.credentials_override {
            return Ok(c.clone());
        }
        resolve_aws_credentials_async(self.profile.clone()).await
    }

    /// Validates an optional endpoint override using `OutboundNetPolicy` from `p2a-security`
    /// (`AGENTS.md` §15.4, `P2-2`).
    pub fn validate_endpoint_override(&self) -> Result<(), PortError> {
        let Some(ref raw) = self.endpoint_override else {
            return Ok(());
        };
        self.net_policy
            .validate_url(raw)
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

    /// Resolves `(full_url, sigv4_host_header, canonical_path)` for an AWS Query/JSON-RPC
    /// service call and validates the resulting URL synchronously against `self.net_policy`.
    pub(super) fn resolve_target(
        &self,
        default_host: &str,
        override_path: &str,
        query: Option<&str>,
    ) -> Result<(String, String, String), PortError> {
        let (url, path) = if let Some(ref base) = self.endpoint_override {
            let trimmed = base.trim().trim_end_matches('/');
            let full = match query {
                Some(q) if !q.is_empty() => format!("{trimmed}{override_path}?{q}"),
                _ => format!("{trimmed}{override_path}"),
            };
            (full, override_path.to_string())
        } else {
            let full = match query {
                Some(q) if !q.is_empty() => format!("https://{default_host}/?{q}"),
                _ => format!("https://{default_host}/"),
            };
            (full, "/".to_string())
        };

        let host_header = self.validate_and_host_header(&url)?;
        Ok((url, host_header, path))
    }

    /// Resolves `(full_url, sigv4_host_header, canonical_uri)` for AWS REST-XML / REST-JSON
    /// endpoints (`s3`, `cloudfront`, `lambda`, `apigateway`, `appsync`) so the exact
    /// `canonical_uri` is signed and sent on both live HTTPS and loopback overrides.
    pub(super) fn resolve_rest_target(
        &self,
        default_host: &str,
        canonical_uri: &str,
        override_prefix: &str,
        query: Option<&str>,
    ) -> Result<(String, String, String), PortError> {
        let norm_uri = if canonical_uri.starts_with('/') {
            canonical_uri.to_string()
        } else {
            format!("/{canonical_uri}")
        };
        let (url, path) = if let Some(ref base) = self.endpoint_override {
            let trimmed = base.trim().trim_end_matches('/');
            let prefix = override_prefix.trim_end_matches('/');
            let path = if prefix.is_empty() {
                norm_uri
            } else {
                format!("{prefix}{norm_uri}")
            };
            let full = match query {
                Some(q) if !q.is_empty() => format!("{trimmed}{path}?{q}"),
                _ => format!("{trimmed}{path}"),
            };
            (full, path)
        } else {
            let full = match query {
                Some(q) if !q.is_empty() => format!("https://{default_host}{norm_uri}?{q}"),
                _ => format!("https://{default_host}{norm_uri}"),
            };
            (full, norm_uri)
        };

        let host_header = self.validate_and_host_header(&url)?;
        Ok((url, host_header, path))
    }

    fn validate_and_host_header(&self, url: &str) -> Result<String, PortError> {
        let validated = self.net_policy.validate_url(url).map_err(|err| {
            PortError::new(
                port_error_codes::POLICY_DENIED,
                PortErrorCategory::PolicyDenied,
                err.to_string(),
                false,
            )
        })?;
        let is_https = url.starts_with("https://");
        let default_port = if is_https { 443 } else { 80 };
        if validated.port == default_port {
            Ok(validated.host)
        } else if validated.host.contains(':') {
            Ok(format!("[{}]:{}", validated.host, validated.port))
        } else {
            Ok(format!("{}:{}", validated.host, validated.port))
        }
    }
}

/// Builds a SigV4-canonical query string sorted lexicographically by parameter name.
pub(super) fn build_sorted_query(params: &BTreeMap<&str, String>) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{}={}", aws_percent_encode(k), aws_percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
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
    let (_endpoint, pinned_client) = validate_and_build_pinned_client(
        &config.net_policy,
        &url,
        Duration::from_secs(5),
        PER_REQUEST_TIMEOUT,
    )
    .await?;

    let signed = sign_aws_request(
        creds,
        &SigV4Request {
            service: spec.service,
            region: spec.region,
            method: "POST",
            host: &host,
            canonical_uri: &path,
            canonical_query: "",
            payload: spec.payload.as_bytes(),
        },
    );
    let mut rb = pinned_client
        .post(&url)
        .header("Content-Type", "application/x-amz-json-1.1")
        .header("X-Amz-Target", spec.amz_target)
        .body(spec.payload);
    for (k, v) in signed {
        rb = rb.header(k, v);
    }

    let context = format!("AWS {}:{}", spec.service, spec.action);
    let mut resp = rb
        .send()
        .await
        .map_err(|e| redact_reqwest_error(&context, &e))?;
    let status = resp.status().as_u16();
    let bytes =
        read_bounded_response_bytes(&context, &mut resp, config.max_body_bytes, cancel).await?;

    if !(200..300).contains(&status) {
        return Err(classify_aws_http_status(
            spec.service,
            spec.action,
            status,
            &bytes,
        ));
    }
    serde_json::from_slice(&bytes).map_err(|e| {
        PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("{} returned invalid JSON: {e}", spec.invalid_json_label),
            false,
        )
    })
}

/// RFC-3986 / AWS SigV4 percent-encoding for query parameter values (e.g. `NextToken`).
pub fn aws_percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

pub(super) fn build_aws_http_client() -> Result<reqwest::Client, String> {
    build_http_client(&AiHttpConfig {
        connect_timeout: Duration::from_secs(5),
        total_timeout: PER_REQUEST_TIMEOUT,
        ..AiHttpConfig::default()
    })
    .map_err(|e| e.to_string())
}

pub(super) fn unwrap_pooled_client(
    client: &Result<reqwest::Client, String>,
) -> Result<&reqwest::Client, PortError> {
    client.as_ref().map_err(|msg| {
        PortError::new(
            port_error_codes::INTERNAL,
            PortErrorCategory::Internal,
            format!("failed to construct AWS HTTP client: {msg}"),
            false,
        )
    })
}

pub(super) fn redact_reqwest_error(context: &str, err: &reqwest::Error) -> PortError {
    let redactor = Redactor::new();
    let (safe_msg, _) = redactor.redact_text(&err.to_string());
    if err.is_timeout() {
        PortError::new(
            port_error_codes::TIMEOUT,
            PortErrorCategory::Timeout,
            format!("{context} request timed out: {safe_msg}"),
            true,
        )
    } else {
        PortError::new(
            port_error_codes::NETWORK_ERROR,
            PortErrorCategory::Network,
            format!("{context} network error: {safe_msg}"),
            true,
        )
    }
}

/// Classifies non-2xx AWS HTTP responses consistently with redacted body snippets:
/// - `401 | 403` -> non-retryable `Auth` (`PORT_AUTH_FAILED`)
/// - `429` -> retryable `RateLimited` (`PORT_RATE_LIMITED`)
/// - `500..=599` -> retryable `Network` (`PORT_NETWORK_ERROR`, service unavailable)
/// - Other `4xx` / unexpected non-2xx -> non-retryable `InvalidResponse` (`PORT_INVALID_RESPONSE`)
pub fn classify_aws_http_status(
    service: &str,
    action: &str,
    status: u16,
    body_bytes: &[u8],
) -> PortError {
    let raw_snippet: String = String::from_utf8_lossy(body_bytes)
        .chars()
        .take(240)
        .collect();
    let redactor = Redactor::new();
    let (safe_snippet, _) = redactor.redact_text(&raw_snippet);

    match status {
        401 | 403 => PortError::new(
            port_error_codes::AUTH_FAILED,
            PortErrorCategory::Auth,
            format!("AccessDenied on {service}:{action} (HTTP {status}): {safe_snippet}"),
            false,
        )
        .with_status(status),
        429 => PortError::new(
            port_error_codes::RATE_LIMITED,
            PortErrorCategory::RateLimited,
            format!("ThrottlingException on {service}:{action} (HTTP 429): {safe_snippet}"),
            true,
        )
        .with_status(status),
        500..=599 => PortError::new(
            port_error_codes::NETWORK_ERROR,
            PortErrorCategory::Network,
            format!("AWS {service}:{action} unavailable (HTTP {status}): {safe_snippet}"),
            true,
        )
        .with_status(status),
        _ => PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("AWS {service}:{action} rejected request (HTTP {status}): {safe_snippet}"),
            false,
        )
        .with_status(status),
    }
}
