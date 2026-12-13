//! Shared AWS Live configuration, pooled HTTP client helpers, URL/SSRF validation,
//! SigV4 JSON-RPC transport, percent-encoding, and redacted HTTP error classification.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use p2a_ports::{port_error_codes, PortError, PortErrorCategory};
use p2a_security::{OutboundNetPolicy, Redactor};

use crate::ai::http_transport::{build_http_client, AiHttpConfig};
use crate::cloud::sigv4::{resolve_aws_credentials_async, AwsCredentials};

pub(super) const PER_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const TOTAL_SCAN_TIMEOUT: Duration = Duration::from_secs(120);
pub(super) const MAX_THROTTLE_ATTEMPTS: usize = 3;
pub(super) const AWS_MAX_RETRY_AFTER_SECS: u64 = 5;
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

pub(super) fn scrub_port_error_credentials(
    mut err: PortError,
    creds: &AwsCredentials,
) -> PortError {
    let (mut msg, _) = Redactor::new().redact_text(&err.message);
    for secret in [
        Some(creds.access_key_id.trim()),
        Some(creds.secret_access_key.expose_secret().trim()),
        creds
            .session_token
            .as_ref()
            .map(|s| s.expose_secret().trim()),
    ]
    .into_iter()
    .flatten()
    {
        if !secret.is_empty() && msg.contains(secret) {
            msg = msg.replace(secret, "[REDACTED]");
        }
    }
    err.message = msg;
    err
}

fn is_aws_throttling_body(snippet: &str) -> bool {
    let lower = snippet.to_ascii_lowercase();
    lower.contains("throttlingexception")
        || lower.contains("toomanyrequestsexception")
        || lower.contains("requestlimitexceeded")
        || lower.contains("provisionedthroughputexceededexception")
        || lower.contains("<code>throttling</code>")
        || lower.contains("\"throttling\"")
}

/// Classifies non-2xx AWS HTTP responses consistently with redacted body snippets:
/// - `401 | 403` -> non-retryable `Auth` (`PORT_AUTH_FAILED`)
/// - `429` (or AWS `400` throttling payloads) -> retryable `RateLimited` (`PORT_RATE_LIMITED`)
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

    if status == 429 || (status == 400 && is_aws_throttling_body(&safe_snippet)) {
        return PortError::new(
            port_error_codes::RATE_LIMITED,
            PortErrorCategory::RateLimited,
            format!("ThrottlingException on {service}:{action} (HTTP {status}): {safe_snippet}"),
            true,
        )
        .with_status(status);
    }

    match status {
        401 | 403 => PortError::new(
            port_error_codes::AUTH_FAILED,
            PortErrorCategory::Auth,
            format!("AccessDenied on {service}:{action} (HTTP {status}): {safe_snippet}"),
            false,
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
