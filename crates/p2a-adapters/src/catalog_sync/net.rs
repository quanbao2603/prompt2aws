//! Connection-bound SSRF DNS pinning and bounded HTTPS fetcher for AWS icon sync (`F-R17-04`).
//!
//! Enforces [`OutboundNetPolicy::for_aws_icon_sync()`] + bounded DNS resolution and binds
//! `ureq::Agent` exclusively to pre-validated `SocketAddr`s via [`PinnedUreqResolver`],
//! disabling automatic redirects and revalidating every manual redirect hop (`<= 5`).

use std::io::Read;
use std::net::SocketAddr;
use std::time::Duration;

use p2a_ports::{port_error_codes, CancellationCheck, PortError, PortErrorCategory};
use p2a_security::{OutboundNetPolicy, ValidatedEndpoint};
use ureq::http::Uri;
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

pub(crate) const MAX_REDIRECTS: usize = 5;

fn net_err(msg: impl Into<String>, retryable: bool) -> PortError {
    PortError::new(
        port_error_codes::NETWORK_ERROR,
        PortErrorCategory::Network,
        msg,
        retryable,
    )
}

fn invalid_resp_err(msg: impl Into<String>) -> PortError {
    PortError::new(
        port_error_codes::INVALID_RESPONSE,
        PortErrorCategory::InvalidResponse,
        msg,
        false,
    )
}

/// Connection-bound `ureq` DNS resolver strictly returning pre-validated `SocketAddr`s
/// from [`ValidatedEndpoint`] without performing any second OS DNS lookup (`F-R17-04`).
#[derive(Debug, Clone)]
pub struct PinnedUreqResolver {
    expected_host: String,
    expected_port: u16,
    pinned_addrs: Vec<SocketAddr>,
}

impl PinnedUreqResolver {
    pub fn new(endpoint: &ValidatedEndpoint) -> Result<Self, PortError> {
        let expected_host = endpoint.host.trim().to_ascii_lowercase();
        let pinned_addrs = endpoint.socket_addrs();
        if expected_host.is_empty() || pinned_addrs.is_empty() {
            return Err(PortError::policy_denied(format!(
                "SSRF pinned ureq resolver refused empty host or addresses for '{}'",
                endpoint.url
            )));
        }
        Ok(Self {
            expected_host,
            expected_port: endpoint.port,
            pinned_addrs,
        })
    }

    pub fn expected_host(&self) -> &str {
        &self.expected_host
    }

    pub fn expected_port(&self) -> u16 {
        self.expected_port
    }

    pub fn pinned_addrs(&self) -> &[SocketAddr] {
        &self.pinned_addrs
    }
}

impl Resolver for PinnedUreqResolver {
    fn resolve(
        &self,
        uri: &Uri,
        _config: &ureq::config::Config,
        _timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let Some(scheme) = uri.scheme() else {
            return Err(ureq::Error::HostNotFound);
        };
        let Some(authority) = uri.authority() else {
            return Err(ureq::Error::HostNotFound);
        };
        let raw_host = authority.host();
        let norm_host = raw_host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(raw_host)
            .to_ascii_lowercase();
        let default_port = match scheme.as_str() {
            "https" => Some(443),
            "http" => Some(80),
            _ => None,
        };
        let port = authority.port_u16().or(default_port);

        if norm_host != self.expected_host
            || port != Some(self.expected_port)
            || self.pinned_addrs.is_empty()
        {
            return Err(ureq::Error::HostNotFound);
        }

        const MAX_PINNED_ADDRS: usize = 16;
        let mut result = self.empty();
        for addr in self.pinned_addrs.iter().take(MAX_PINNED_ADDRS) {
            result.push(*addr);
        }
        if result.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(result)
    }
}

/// Builds a `ureq::Agent` with `max_redirects(0)` and DNS pinned strictly to `endpoint`.
pub fn build_pinned_ureq_agent(endpoint: &ValidatedEndpoint) -> Result<ureq::Agent, PortError> {
    let resolver = PinnedUreqResolver::new(endpoint)?;
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(120)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    Ok(ureq::Agent::with_parts(
        config,
        DefaultConnector::default(),
        resolver,
    ))
}

fn resolve_redirect(current: &str, location: &str) -> Result<String, PortError> {
    let loc = location.trim();
    if loc.starts_with("https://") || loc.starts_with("http://") {
        return Ok(loc.to_string());
    }
    if loc.starts_with("//") {
        return if current.starts_with("http://") {
            Ok(format!("http:{loc}"))
        } else {
            Ok(format!("https:{loc}"))
        };
    }
    if let Some((scheme, rest)) = current
        .strip_prefix("https://")
        .map(|r| ("https", r))
        .or_else(|| current.strip_prefix("http://").map(|r| ("http", r)))
    {
        let origin_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let origin = &rest[..origin_end];
        if loc.starts_with('/') {
            return Ok(format!("{scheme}://{origin}{loc}"));
        }
    }
    Err(invalid_resp_err(format!(
        "unsupported relative redirect '{loc}' from '{current}'"
    )))
}

/// Fetches an official AWS icon URL using [`OutboundNetPolicy::for_aws_icon_sync()`]
/// with bounded DNS resolution, connection-bound IP pinning, and revalidated redirects.
pub fn fetch_https_bounded(
    initial_url: &str,
    max_bytes: u64,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<u8>, PortError> {
    fetch_https_bounded_with_policy(initial_url, max_bytes, None, cancel)
}

/// Variant of [`fetch_https_bounded`] honoring an explicit [`OutboundNetPolicy`] override
/// (e.g., cold-start denied-egress policy or loopback test policy).
pub fn fetch_https_bounded_with_policy(
    initial_url: &str,
    max_bytes: u64,
    policy_override: Option<&OutboundNetPolicy>,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<u8>, PortError> {
    match policy_override {
        Some(policy) => fetch_with_policy_bounded(policy, initial_url, max_bytes, cancel),
        None => {
            let policy = OutboundNetPolicy::for_aws_icon_sync();
            fetch_with_policy_bounded(&policy, initial_url, max_bytes, cancel)
        }
    }
}

/// Fetches a URL enforcing `policy` via `validate_url_with_dns` and pinned `ureq::Agent` per hop.
pub fn fetch_with_policy_bounded(
    policy: &OutboundNetPolicy,
    initial_url: &str,
    max_bytes: u64,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<u8>, PortError> {
    fetch_with_policy_and_dns_bounded(policy, initial_url, max_bytes, cancel, |pol, url| {
        pol.validate_url_with_dns(url)
            .map_err(|e| PortError::policy_denied(e.to_string()))
    })
}

/// Streams a response body through a bounded buffer while retaining SSRF validation and redirects.
/// The consumer is invoked only for successful responses and must consume incrementally.
pub fn stream_with_policy_bounded<F, C>(
    policy: &OutboundNetPolicy,
    initial_url: &str,
    max_bytes: u64,
    cancel: &dyn CancellationCheck,
    mut consume: C,
    mut resolve_hop: F,
) -> Result<(), PortError>
where
    F: FnMut(&OutboundNetPolicy, &str) -> Result<ValidatedEndpoint, PortError>,
    C: FnMut(u16, &str, &mut dyn Read) -> Result<(), PortError>,
{
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }
    let mut current_url = initial_url.trim().to_string();
    for hop in 0..=MAX_REDIRECTS {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let endpoint = resolve_hop(policy, &current_url)?;
        let agent = build_pinned_ureq_agent(&endpoint)?;
        let mut response = agent
            .get(&endpoint.url)
            .header("User-Agent", "prompt2aws/0.1")
            .call()
            .map_err(|err| {
                net_err(
                    format!("HTTP request failed for '{}': {err}", endpoint.url),
                    true,
                )
            })?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_REDIRECTS {
                return Err(invalid_resp_err("redirect limit exceeded"));
            }
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    invalid_resp_err(format!("redirect HTTP {status} missing Location header"))
                })?;
            current_url = resolve_redirect(&endpoint.url, location)?;
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(net_err(
                format!("HTTP {status} while fetching '{}'", endpoint.url),
                status >= 500,
            )
            .with_status(status));
        }
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let mut reader = response
            .body_mut()
            .as_reader()
            .take(max_bytes.saturating_add(1));
        let mut limited = reader.by_ref();
        consume(status, &content_type, &mut limited)?;
        if reader.limit() == 0 {
            return Err(PortError::new(
                port_error_codes::SIZE_LIMIT,
                PortErrorCategory::SizeLimit,
                format!(
                    "response from '{}' exceeded max size limit ({max_bytes} bytes)",
                    endpoint.url
                ),
                false,
            ));
        }
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        return Ok(());
    }
    Err(invalid_resp_err("redirect loop"))
}

/// Fetches a URL using a caller-supplied DNS validation closure per hop, enabling deterministic
/// DNS-rebinding and redirect SSRF tests while sharing the exact pinned `ureq::Agent` path.
pub fn fetch_with_policy_and_dns_bounded<F>(
    policy: &OutboundNetPolicy,
    initial_url: &str,
    max_bytes: u64,
    cancel: &dyn CancellationCheck,
    mut resolve_hop: F,
) -> Result<Vec<u8>, PortError>
where
    F: FnMut(&OutboundNetPolicy, &str) -> Result<ValidatedEndpoint, PortError>,
{
    if cancel.is_cancelled() {
        return Err(PortError::cancelled());
    }
    let mut current_url = initial_url.trim().to_string();

    for hop in 0..=MAX_REDIRECTS {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let endpoint = resolve_hop(policy, &current_url)?;
        let agent = build_pinned_ureq_agent(&endpoint)?;

        let mut response = agent
            .get(&endpoint.url)
            .header("User-Agent", "prompt2aws/0.1")
            .call()
            .map_err(|err| {
                net_err(
                    format!("HTTP request failed for '{}': {err}", endpoint.url),
                    true,
                )
            })?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_REDIRECTS {
                return Err(invalid_resp_err(format!(
                    "redirect limit exceeded ({MAX_REDIRECTS}) while fetching '{initial_url}'"
                )));
            }
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    invalid_resp_err(format!("redirect HTTP {status} missing Location header"))
                })?;
            current_url = resolve_redirect(&endpoint.url, location)?;
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(net_err(
                format!("HTTP {status} while fetching '{}'", endpoint.url),
                status >= 500,
            )
            .with_status(status));
        }
        let mut reader = response.body_mut().as_reader().take(max_bytes + 1);
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf).map_err(|err| {
            net_err(
                format!(
                    "failed reading response body from '{}': {err}",
                    endpoint.url
                ),
                true,
            )
        })?;
        if buf.len() as u64 > max_bytes {
            return Err(PortError::new(
                port_error_codes::SIZE_LIMIT,
                PortErrorCategory::SizeLimit,
                format!(
                    "response from '{}' exceeded max size limit ({max_bytes} bytes)",
                    endpoint.url
                ),
                false,
            ));
        }
        return Ok(buf);
    }
    Err(invalid_resp_err(format!(
        "redirect loop while fetching '{initial_url}'"
    )))
}
