//! Local MiniStack read-only discovery adapter enforcing strict loopback SSRF allowlist
//! and narrowed `ministack_capabilities()` (`AGENTS.md` §8 & §15).

use std::collections::BTreeMap;
use std::time::Duration;

use p2a_ports::{
    port_error_codes, BoxFuture, CancellationCheck, CloudDiscoveryPort, CloudTargetKind,
    DiscoveredGraph, DiscoveryRequest, PortError, PortErrorCategory,
};
use p2a_schema::catalog::CapabilityMatrix;
use p2a_security::OutboundNetPolicy;

use crate::cloud::capabilities::ministack_capabilities;

/// Loopback-confined MiniStack adapter (never allows non-loopback SSRF or redirects).
#[derive(Debug, Clone)]
pub struct MiniStackDiscoveryAdapter {
    endpoint: String,
    policy: OutboundNetPolicy,
    timeout: Duration,
}

impl MiniStackDiscoveryAdapter {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            policy: OutboundNetPolicy::for_local_ministack(),
            timeout: Duration::from_secs(20),
        }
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
        request: DiscoveryRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<DiscoveredGraph, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            self.validate_endpoint()?;

            // Verify local MiniStack health endpoint (redirects disabled, bounded timeout).
            let client = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .timeout(self.timeout)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| {
                    PortError::new(
                        port_error_codes::INTERNAL,
                        PortErrorCategory::Internal,
                        e.to_string(),
                        false,
                    )
                })?;

            let health_url = format!("{}/_ministack/health", self.endpoint.trim_end_matches('/'));
            self.policy
                .validate_url(&health_url)
                .map_err(|e| PortError::policy_denied(e.to_string()))?;

            let resp = client.get(&health_url).send().await.map_err(|e| {
                PortError::new(
                    port_error_codes::NETWORK_ERROR,
                    PortErrorCategory::Network,
                    format!("MiniStack loopback unreachable at '{}': {e}", self.endpoint),
                    true,
                )
            })?;
            if !resp.status().is_success() {
                return Err(PortError::new(
                    port_error_codes::NETWORK_ERROR,
                    PortErrorCategory::Network,
                    format!("MiniStack health returned HTTP {}", resp.status().as_u16()),
                    true,
                ));
            }

            Ok(DiscoveredGraph {
                scan_id: format!("scan_ministack_{}", request.region),
                target_kind: CloudTargetKind::MiniStack,
                region: request.region,
                account_alias: Some("ministack-local".to_string()),
                scanned_at_epoch_secs: 0,
                resources: Vec::new(),
                relations: Vec::new(),
                partial_failures: Vec::new(),
                truncated_at_limit: false,
            })
        })
    }
}
