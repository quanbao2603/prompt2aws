//! Local MiniStack adapter enforcing strict loopback SSRF allowlist and truthful
//! `ministack_capabilities()` (`AGENTS.md` §8 & §15, `P1-7`).
//!
//! Live MiniStack resource enumeration endpoints are not implemented yet; `discover()`
//! therefore fails explicitly with `CLOUD_MINISTACK_DISCOVERY_UNSUPPORTED` instead of
//! pretending discovery succeeded with an empty `DiscoveredGraph`.

use std::collections::BTreeMap;
use std::time::Duration;

use p2a_ports::{
    port_error_codes, BoxFuture, CancellationCheck, CloudDiscoveryPort, CloudTargetKind,
    DiscoveredGraph, DiscoveryRequest, PortError, PortErrorCategory,
};
use p2a_schema::catalog::CapabilityMatrix;
use p2a_security::{OutboundNetPolicy, Redactor};

use crate::ai::http_transport::{read_bounded_response_bytes, validate_url_with_dns_async};
use crate::cloud::capabilities::ministack_capabilities;

pub const MINISTACK_DISCOVERY_UNSUPPORTED_CODE: &str = "CLOUD_MINISTACK_DISCOVERY_UNSUPPORTED";
const MINISTACK_HEALTH_MAX_BYTES: usize = 64 * 1024;

/// Loopback-confined MiniStack adapter (never allows non-loopback SSRF or redirects).
#[derive(Debug, Clone)]
pub struct MiniStackDiscoveryAdapter {
    endpoint: String,
    policy: OutboundNetPolicy,
    client: Result<reqwest::Client, String>,
}

impl MiniStackDiscoveryAdapter {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self::new_with_policy(endpoint, OutboundNetPolicy::for_local_ministack())
    }

    pub fn new_with_policy(endpoint: impl Into<String>, policy: OutboundNetPolicy) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string());
        Self {
            endpoint: endpoint.into(),
            policy,
            client,
        }
    }

    fn http_client(&self) -> Result<&reqwest::Client, PortError> {
        self.client.as_ref().map_err(|msg| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed constructing MiniStack HTTP client: {msg}"),
                false,
            )
        })
    }

    pub fn validate_endpoint(&self) -> Result<(), PortError> {
        self.policy
            .validate_url(&self.endpoint)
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

    /// Verifies that a local MiniStack daemon is reachable at `/_ministack/health`
    /// under strict loopback SSRF policy and bounded response size.
    pub async fn check_health(&self, cancel: &dyn CancellationCheck) -> Result<(), PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        self.validate_endpoint()?;
        let health_url = format!("{}/_ministack/health", self.endpoint.trim_end_matches('/'));
        validate_url_with_dns_async(&self.policy, &health_url).await?;

        let client = self.http_client()?;
        let mut resp = client.get(&health_url).send().await.map_err(|e| {
            let redactor = Redactor::new();
            let (msg, _) = redactor.redact_text(&e.to_string());
            PortError::new(
                port_error_codes::NETWORK_ERROR,
                PortErrorCategory::Network,
                format!(
                    "MiniStack loopback unreachable at '{}': {msg}",
                    self.endpoint
                ),
                true,
            )
        })?;
        let status = resp.status().as_u16();
        let _ =
            read_bounded_response_bytes("ministack", &mut resp, MINISTACK_HEALTH_MAX_BYTES, cancel)
                .await?;
        if !(200..300).contains(&status) {
            return Err(PortError::new(
                port_error_codes::NETWORK_ERROR,
                PortErrorCategory::Network,
                format!("MiniStack health returned HTTP {status}"),
                status >= 500,
            ));
        }
        Ok(())
    }
}

impl CloudDiscoveryPort for MiniStackDiscoveryAdapter {
    fn provider_kind(&self) -> CloudTargetKind {
        CloudTargetKind::MiniStack
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilityMatrix> {
        ministack_capabilities()
    }

    fn discover<'a>(
        &'a self,
        _request: DiscoveryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<DiscoveredGraph, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            self.validate_endpoint()?;
            Err(PortError::new(
                MINISTACK_DISCOVERY_UNSUPPORTED_CODE,
                PortErrorCategory::NotSupported,
                "MiniStack live resource discovery endpoints are not implemented yet (health-check only); use 'mock' or 'aws-live' for cloud discovery",
                false,
            ))
        })
    }
}
