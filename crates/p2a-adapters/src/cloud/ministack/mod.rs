//! Local MiniStack / LocalStack adapter enforcing strict loopback SSRF allowlist,
//! disabled redirects, bounded response reads, per-service `partial_failures` isolation,
//! and truthful `ministack_capabilities()` (`AGENTS.md` §8 & §15, `P1-7`).

mod actions;
mod normalizer;

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use p2a_ports::{
    port_error_codes, BoxFuture, CancellationCheck, CloudDiscoveryPort, CloudTargetKind,
    DiscoveredGraph, DiscoveryRequest, MinistackHealthReport, PortError, PortErrorCategory,
    MAX_DISCOVERED_RESOURCES,
};
use p2a_schema::catalog::CapabilityMatrix;
use p2a_security::{OutboundNetPolicy, Redactor};

use crate::cloud::capabilities::ministack_capabilities;
use crate::shared::http_transport::{
    read_bounded_response_bytes, validate_and_build_pinned_client,
};

use actions::{mini_err, query_action_json, MiniStackAction};
use normalizer::extract_ministack_action;

const MINISTACK_HEALTH_MAX_BYTES: usize = 64 * 1024;

/// Loopback-confined MiniStack adapter (never allows non-loopback SSRF or redirects).
#[derive(Debug, Clone)]
pub struct MiniStackDiscoveryAdapter {
    endpoint: String,
    policy: OutboundNetPolicy,
}

impl MiniStackDiscoveryAdapter {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self::new_with_policy(endpoint, OutboundNetPolicy::for_local_ministack())
    }

    pub fn new_with_policy(endpoint: impl Into<String>, policy: OutboundNetPolicy) -> Self {
        Self {
            endpoint: endpoint.into(),
            policy,
        }
    }

    pub fn with_net_policy(mut self, policy: OutboundNetPolicy) -> Self {
        self.policy = policy;
        self
    }

    pub fn validate_endpoint(&self) -> Result<(), PortError> {
        self.policy
            .validate_url(&self.endpoint)
            .map(|_| ())
            .map_err(|err| {
                mini_err(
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
        let (_endpoint, pinned_client) = validate_and_build_pinned_client(
            &self.policy,
            &health_url,
            Duration::from_secs(5),
            Duration::from_secs(20),
        )
        .await?;

        let mut resp = pinned_client.get(&health_url).send().await.map_err(|e| {
            let (msg, _) = Redactor::new().redact_text(&e.to_string());
            mini_err(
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
            return Err(mini_err(
                port_error_codes::NETWORK_ERROR,
                PortErrorCategory::Network,
                format!("MiniStack health returned HTTP {status}"),
                status >= 500,
            ));
        }
        Ok(())
    }

    /// Probes `/_ministack/health` (falling back to `/_localstack/health` on HTTP 404)
    /// and returns a structured reachability report instead of failing on unreachable daemons.
    pub async fn probe_health(
        &self,
        cancel: &dyn CancellationCheck,
    ) -> Result<MinistackHealthReport, PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let base = self.endpoint.trim().trim_end_matches('/').to_string();
        self.validate_endpoint()?;
        let started = Instant::now();
        let candidates = [
            format!("{base}/_ministack/health"),
            format!("{base}/_localstack/health"),
        ];
        let mut last_status: Option<u16> = None;
        let mut last_err_msg: Option<String> = None;
        for probe_url in candidates {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let (_target, pinned_client) = validate_and_build_pinned_client(
                &self.policy,
                &probe_url,
                Duration::from_secs(3),
                Duration::from_secs(10),
            )
            .await?;
            match pinned_client.get(&probe_url).send().await {
                Ok(mut resp) => {
                    let status = resp.status().as_u16();
                    let _ = read_bounded_response_bytes(
                        "ministack",
                        &mut resp,
                        MINISTACK_HEALTH_MAX_BYTES,
                        cancel,
                    )
                    .await?;
                    last_status = Some(status);
                    let latency_ms = started.elapsed().as_millis() as u64;
                    if (200..300).contains(&status) {
                        return Ok(MinistackHealthReport {
                            reachable: true,
                            endpoint: base,
                            status_code: Some(status),
                            latency_ms,
                            message: format!("MiniStack reachable (HTTP {status})"),
                        });
                    }
                    if status == 404 {
                        continue;
                    }
                    return Ok(MinistackHealthReport {
                        reachable: false,
                        endpoint: base,
                        status_code: Some(status),
                        latency_ms,
                        message: format!("MiniStack health returned HTTP {status}"),
                    });
                }
                Err(e) => {
                    let (safe_msg, _) = Redactor::new().redact_text(&e.to_string());
                    last_err_msg = Some(safe_msg);
                    continue;
                }
            }
        }
        let latency_ms = started.elapsed().as_millis() as u64;
        let message = last_err_msg.map_or_else(
            || {
                format!(
                    "MiniStack health endpoint not found (HTTP {})",
                    last_status.unwrap_or(404)
                )
            },
            |m| format!("MiniStack unreachable at '{base}': {m}"),
        );
        Ok(MinistackHealthReport {
            reachable: false,
            endpoint: base,
            status_code: last_status,
            latency_ms,
            message,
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
            let (_endpoint, pinned_client) = validate_and_build_pinned_client(
                &self.policy,
                &self.endpoint,
                Duration::from_secs(5),
                Duration::from_secs(20),
            )
            .await?;

            let region = if request.region.trim().is_empty() {
                "us-east-1".to_string()
            } else {
                request.region.clone()
            };
            let cap = request.max_resources.clamp(1, MAX_DISCOVERED_RESOURCES);
            let mut resources = Vec::new();
            let mut partial_failures = Vec::new();
            let mut truncated = false;

            for &action in MiniStackAction::ALL {
                if cancel.is_cancelled() {
                    return Err(PortError::cancelled());
                }
                if !action.matches_requested(&request.requested_services) {
                    continue;
                }
                match query_action_json(
                    &self.endpoint,
                    &self.policy,
                    action,
                    &pinned_client,
                    cancel,
                )
                .await
                {
                    Ok(val) => {
                        extract_ministack_action(
                            action,
                            &val,
                            &region,
                            cap,
                            &mut resources,
                            &mut truncated,
                        );
                        if truncated {
                            break;
                        }
                    }
                    Err(err)
                        if matches!(
                            err.category,
                            PortErrorCategory::Cancelled
                                | PortErrorCategory::SizeLimit
                                | PortErrorCategory::PolicyDenied
                        ) =>
                    {
                        return Err(err);
                    }
                    Err(err) => {
                        partial_failures.push(err.message);
                    }
                }
            }

            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);

            Ok(DiscoveredGraph {
                scan_id: format!("scan_ministack_{region}_{now}"),
                target_kind: CloudTargetKind::MiniStack,
                region,
                account_alias: request
                    .account_alias
                    .or_else(|| Some("ministack-local".to_string())),
                scanned_at_epoch_secs: now,
                resources,
                relations: Vec::new(),
                partial_failures,
                truncated_at_limit: truncated,
            })
        })
    }
}
