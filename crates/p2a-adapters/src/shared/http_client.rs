//! Pooled SSRF-validated `reqwest::Client` builder, `reqwest::dns::Resolve` adapters,
//! and non-blocking secret lookup (`F-R17-04`, `CORE-P1-2`).

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use p2a_ports::{
    port_error_codes, PortError, PortErrorCategory, SecretKey, SecretReader, SecretString,
};
use p2a_security::{OutboundNetPolicy, ValidatedEndpoint};

const MAX_POOLED_CLIENTS: usize = 32;

type PolicyPoolKey = (Vec<String>, bool, Vec<u16>, bool, Duration);
type PooledClientKey = (PolicyPoolKey, u16, u64, u64);

fn client_pool() -> &'static Mutex<Vec<(PooledClientKey, reqwest::Client)>> {
    static POOL: OnceLock<Mutex<Vec<(PooledClientKey, reqwest::Client)>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(Vec::new()))
}

/// Connection-bound DNS resolver for `reqwest::Client` pinning every TCP dial strictly
/// to the pre-validated `SocketAddr` list from [`ValidatedEndpoint`] (`F-R17-04`).
#[derive(Debug, Clone)]
pub struct PinnedDnsResolver {
    expected_host: String,
    pinned_addrs: Vec<SocketAddr>,
}

impl PinnedDnsResolver {
    pub fn new(endpoint: &ValidatedEndpoint) -> Result<Self, PortError> {
        let expected_host = endpoint.host.trim().to_ascii_lowercase();
        let pinned_addrs = endpoint.socket_addrs();
        if expected_host.is_empty() || pinned_addrs.is_empty() {
            return Err(PortError::policy_denied(format!(
                "SSRF pinned DNS resolver refused empty host or addresses for '{}'",
                endpoint.url
            )));
        }
        Ok(Self {
            expected_host,
            pinned_addrs,
        })
    }

    pub fn expected_host(&self) -> &str {
        &self.expected_host
    }

    pub fn pinned_addrs(&self) -> &[SocketAddr] {
        &self.pinned_addrs
    }
}

impl reqwest::dns::Resolve for PinnedDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let requested = name.as_str().trim().to_ascii_lowercase();
        let requested_norm = requested
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(&requested);
        if requested_norm != self.expected_host || self.pinned_addrs.is_empty() {
            let expected = self.expected_host.clone();
            return Box::pin(std::future::ready(Err(Box::new(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "SSRF pinned DNS resolver rejected host '{requested_norm}' (expected '{expected}')"
                ),
            ))
                as Box<dyn std::error::Error + Send + Sync>)));
        }
        let addrs: reqwest::dns::Addrs = Box::new(self.pinned_addrs.clone().into_iter());
        Box::pin(std::future::ready(Ok(addrs)))
    }
}

/// Pooled `reqwest::dns::Resolve` adapter delegating every lookup to `OutboundNetPolicy`
/// (`p2a_security::net_policy::dns`), inheriting bounded concurrency and TTL caching (`CORE-P1-2`).
#[derive(Debug, Clone)]
pub struct ValidatedDnsResolver {
    policy: OutboundNetPolicy,
    port: u16,
}

impl ValidatedDnsResolver {
    pub fn new(policy: OutboundNetPolicy, port: u16) -> Self {
        Self { policy, port }
    }
}

impl reqwest::dns::Resolve for ValidatedDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let policy = self.policy.clone();
        let port = self.port;
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs =
                tokio::task::spawn_blocking(move || policy.resolve_validated_addrs(&host, port))
                    .await
                    .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> {
                        Box::new(std::io::Error::other(format!(
                            "SSRF DNS verification task failed: {e}"
                        )))
                    })?
                    .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> {
                        Box::new(std::io::Error::new(
                            std::io::ErrorKind::PermissionDenied,
                            e.to_string(),
                        ))
                    })?;
            let iter: reqwest::dns::Addrs = Box::new(addrs.into_iter());
            Ok(iter)
        })
    }
}

pub(crate) fn internal_err(msg: String) -> PortError {
    PortError::new(
        port_error_codes::INTERNAL,
        PortErrorCategory::Internal,
        msg,
        false,
    )
}

/// Constructs a `reqwest::Client` with redirects disabled and DNS pinned strictly to `endpoint`.
pub fn build_pinned_http_client_for_endpoint(
    endpoint: &ValidatedEndpoint,
    connect_timeout: Duration,
    total_timeout: Duration,
) -> Result<reqwest::Client, PortError> {
    let resolver = Arc::new(PinnedDnsResolver::new(endpoint)?);
    reqwest::Client::builder()
        .connect_timeout(connect_timeout)
        .timeout(total_timeout)
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(resolver)
        .build()
        .map_err(|e| internal_err(format!("failed to construct pinned HTTP client: {e}")))
}

/// Validates URL syntax, allowlist, AND DNS-resolved IP addresses off the async worker thread,
/// returning the pinned [`ValidatedEndpoint`] (`F-R17-04`).
pub async fn validate_url_with_dns_async(
    policy: &OutboundNetPolicy,
    url: &str,
) -> Result<ValidatedEndpoint, PortError> {
    let (policy_owned, url_owned) = (policy.clone(), url.to_string());
    tokio::task::spawn_blocking(move || policy_owned.validate_url_with_dns(&url_owned))
        .await
        .map_err(|e| internal_err(format!("SSRF DNS verification task failed: {e}")))?
        .map_err(|e| PortError::policy_denied(e.to_string()))
}

/// Validates `url` via bounded cached DNS resolution and returns a pooled `reqwest::Client`
/// wired with [`ValidatedDnsResolver`] alongside [`ValidatedEndpoint`] (`CORE-P1-2`).
pub async fn validate_and_get_pooled_client(
    policy: &OutboundNetPolicy,
    url: &str,
    connect_timeout: Duration,
    total_timeout: Duration,
) -> Result<(ValidatedEndpoint, reqwest::Client), PortError> {
    let endpoint = validate_url_with_dns_async(policy, url).await?;
    let key: PooledClientKey = (
        policy.pool_cache_key(),
        endpoint.port,
        connect_timeout.as_millis() as u64,
        total_timeout.as_millis() as u64,
    );
    {
        let mut pool = client_pool().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(idx) = pool.iter().position(|(k, _)| k == &key) {
            let entry = pool.remove(idx);
            let client = entry.1.clone();
            pool.push(entry);
            return Ok((endpoint, client));
        }
    }

    let resolver = Arc::new(ValidatedDnsResolver::new(policy.clone(), endpoint.port));
    let client = reqwest::Client::builder()
        .connect_timeout(connect_timeout)
        .timeout(total_timeout)
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(resolver)
        .build()
        .map_err(|e| internal_err(format!("failed to construct pooled HTTP client: {e}")))?;

    let mut pool = client_pool().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(idx) = pool.iter().position(|(k, _)| k == &key) {
        let entry = pool.remove(idx);
        let existing = entry.1.clone();
        pool.push(entry);
        return Ok((endpoint, existing));
    }
    if pool.len() >= MAX_POOLED_CLIENTS {
        pool.remove(0);
    }
    pool.push((key, client.clone()));
    Ok((endpoint, client))
}

/// Compatibility alias returning the pooled SSRF-validated `reqwest::Client` (`F-R17-04`, `CORE-P1-2`).
pub async fn validate_and_build_pinned_client(
    policy: &OutboundNetPolicy,
    url: &str,
    connect_timeout: Duration,
    total_timeout: Duration,
) -> Result<(ValidatedEndpoint, reqwest::Client), PortError> {
    validate_and_get_pooled_client(policy, url, connect_timeout, total_timeout).await
}

/// Loads a BYOK secret from a potentially blocking `SecretReader` on Tokio's blocking pool.
pub async fn get_secret_nonblocking(
    secret_store: &Arc<dyn SecretReader>,
    key: SecretKey,
) -> Result<Option<SecretString>, PortError> {
    let store = Arc::clone(secret_store);
    tokio::task::spawn_blocking(move || store.get_secret(&key))
        .await
        .map_err(|e| internal_err(format!("blocking secret lookup task failed: {e}")))?
}
