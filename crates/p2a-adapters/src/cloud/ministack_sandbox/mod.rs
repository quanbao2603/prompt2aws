//! Loopback-confined MiniStack local sandbox adapter (`OutboundNetPolicy::for_local_ministack()`).
//!
//! Never touches real AWS accounts — enforces strict loopback SSRF policy, SigV4 sandbox signing,
//! bounded response reads, idempotent 13-service deploy/teardown, interactive consoles, and probes.

mod console_handlers;
pub(crate) mod deploy_ops;
mod port_impl;
mod teardown_ops;
pub(crate) mod wire_helpers;

use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use p2a_ports::ministack_sandbox::{
    SandboxDeployRequest, SandboxDeployStatus, SandboxProbeOutcome, SandboxResourceOutcome,
    SandboxResourceSpec,
};
use p2a_ports::{port_error_codes, CancellationCheck, PortError, PortErrorCategory, SecretString};
use p2a_security::{OutboundNetPolicy, Redactor};
use port_impl::failed_outcome;

use crate::shared::aws_sigv4::{sign_aws_request, AwsCredentials, SigV4Request};
use crate::shared::http_transport::{
    read_bounded_response_bytes, send_with_cancel, validate_and_get_pooled_client, SendOutcome,
};
use wire_helpers::SignedCall;

const SANDBOX_MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const SANDBOX_CONNECT_TIMEOUT_SECS: u64 = 5;
const SANDBOX_REQUEST_TIMEOUT_SECS: u64 = 20;

/// Loopback-confined MiniStack local sandbox adapter.
#[derive(Debug, Clone)]
pub struct MiniStackSandboxAdapter {
    policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
}

impl Default for MiniStackSandboxAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl MiniStackSandboxAdapter {
    /// Creates an adapter enforcing strict loopback-only SSRF policy (`127.0.0.1`/`localhost`, port `4566`).
    pub fn new() -> Self {
        Self {
            policy_override: Arc::new(RwLock::new(None)),
        }
    }

    /// Shares a composition-root policy override slot while defaulting to `for_local_ministack()`.
    pub fn with_policy_override(policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>) -> Self {
        Self { policy_override }
    }

    /// Creates an adapter with an explicit loopback policy (e.g., for loopback wire tests).
    pub fn with_explicit_policy(policy: OutboundNetPolicy) -> Self {
        Self {
            policy_override: Arc::new(RwLock::new(Some(policy))),
        }
    }

    fn effective_policy(&self) -> OutboundNetPolicy {
        let guard = self
            .policy_override
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .clone()
            .unwrap_or_else(OutboundNetPolicy::for_local_ministack)
    }

    pub(crate) async fn send_raw(
        &self,
        endpoint: &str,
        region: &str,
        call: SignedCall<'_>,
        cancel: &dyn CancellationCheck,
    ) -> Result<HttpResp, PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let base = endpoint.trim().trim_end_matches('/');
        if base.is_empty() {
            return Err(PortError::invalid_input(
                "MiniStack endpoint must not be empty",
            ));
        }
        let rel = if call.path_and_query.starts_with('/') {
            call.path_and_query.to_string()
        } else {
            format!("/{}", call.path_and_query)
        };
        let full_url = format!("{base}{rel}");
        let policy = self.effective_policy();
        let (validated_endpoint, client) = validate_and_get_pooled_client(
            &policy,
            &full_url,
            Duration::from_secs(SANDBOX_CONNECT_TIMEOUT_SECS),
            Duration::from_secs(SANDBOX_REQUEST_TIMEOUT_SECS),
        )
        .await?;

        let (canonical_uri, canonical_query) = match rel.split_once('?') {
            Some((u, q)) => (u, q),
            None => (rel.as_str(), ""),
        };
        let host = format!("{}:{}", validated_endpoint.host, validated_endpoint.port);
        let creds = AwsCredentials {
            access_key_id: "test".to_string(),
            secret_access_key: SecretString::new("test".to_string()),
            session_token: None,
        };
        let sig_headers = sign_aws_request(
            &creds,
            &SigV4Request {
                service: call.service,
                region,
                method: call.method,
                host: &host,
                canonical_uri,
                canonical_query,
                payload: call.body,
            },
        );

        let method = reqwest::Method::from_bytes(call.method.as_bytes())
            .map_err(|e| PortError::invalid_input(format!("invalid HTTP method: {e}")))?;
        let mut rb = client
            .request(method, &full_url)
            .header("host", &host)
            .timeout(Duration::from_secs(SANDBOX_REQUEST_TIMEOUT_SECS));
        if let Some(ct) = call.content_type {
            rb = rb.header("content-type", ct);
        }
        for (k, v) in &sig_headers {
            rb = rb.header(k.as_str(), v.as_str());
        }
        for (k, v) in &call.extra_headers {
            rb = rb.header(k.as_str(), v.as_str());
        }
        if !call.body.is_empty() {
            rb = rb.body(call.body.to_vec());
        }

        let started = Instant::now();
        let mut resp = match send_with_cancel(
            rb,
            Duration::from_secs(SANDBOX_REQUEST_TIMEOUT_SECS),
            cancel,
        )
        .await
        {
            SendOutcome::Response(r) => r,
            SendOutcome::Cancelled => return Err(PortError::cancelled()),
            SendOutcome::TimedOut => {
                return Err(PortError::new(
                    port_error_codes::TIMEOUT,
                    PortErrorCategory::Timeout,
                    format!("MiniStack loopback request timed out at '{base}'"),
                    true,
                ));
            }
            SendOutcome::Transport(err) => {
                let (msg, _) = Redactor::new().redact_text(&err.to_string());
                return Err(PortError::new(
                    port_error_codes::NETWORK_ERROR,
                    PortErrorCategory::Network,
                    format!("MiniStack loopback unreachable at '{base}': {msg}"),
                    true,
                ));
            }
        };
        let status = resp.status().as_u16();
        let bytes = read_bounded_response_bytes(
            "ministack_sandbox",
            &mut resp,
            SANDBOX_MAX_RESPONSE_BYTES,
            cancel,
        )
        .await?;
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let body = String::from_utf8_lossy(&bytes).to_string();
        Ok(HttpResp {
            status,
            body,
            latency_ms,
        })
    }

    async fn deploy_batch(
        &self,
        req: &SandboxDeployRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<Vec<SandboxResourceOutcome>, PortError> {
        let mut outcomes = Vec::with_capacity(req.resources.len());
        for spec in &req.resources {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            outcomes.push(
                self.deploy_one(&req.endpoint, &req.region, spec, cancel)
                    .await,
            );
        }
        Ok(outcomes)
    }

    async fn teardown_batch(
        &self,
        req: &SandboxDeployRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<Vec<SandboxResourceOutcome>, PortError> {
        let mut outcomes = Vec::with_capacity(req.resources.len());
        for spec in &req.resources {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            outcomes.push(
                self.teardown_one(&req.endpoint, &req.region, spec, cancel)
                    .await,
            );
        }
        Ok(outcomes)
    }

    async fn probe_batch(
        &self,
        req: &SandboxDeployRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<Vec<SandboxProbeOutcome>, PortError> {
        let mut outcomes = Vec::with_capacity(req.resources.len());
        for spec in &req.resources {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            let call_owned = port_impl::probe_request_owned(spec);
            let call = SignedCall {
                service: &call_owned.service,
                method: &call_owned.method,
                path_and_query: &call_owned.path_and_query,
                content_type: call_owned.content_type.as_deref(),
                extra_headers: call_owned.extra_headers,
                body: call_owned.body.as_bytes(),
            };
            let res = self
                .send_raw(&req.endpoint, &req.region, call, cancel)
                .await;
            outcomes.push(port_impl::format_probe_outcome(spec, res));
        }
        Ok(outcomes)
    }

    async fn deploy_one(
        &self,
        endpoint: &str,
        region: &str,
        spec: &SandboxResourceSpec,
        cancel: &dyn CancellationCheck,
    ) -> SandboxResourceOutcome {
        let start = Instant::now();
        let res = self.deploy_call(endpoint, region, spec, cancel).await;
        let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        match res {
            Ok((status, endpoint_ref, message)) => SandboxResourceOutcome {
                node_id: spec.node_id.clone(),
                label: spec.label.clone(),
                service_kind: Some(spec.service_kind),
                resource_name: spec.resource_name.clone(),
                status,
                endpoint_ref,
                message,
                duration_ms,
            },
            Err(err) => failed_outcome(spec, SandboxDeployStatus::Failed, err.message, duration_ms),
        }
    }

    async fn teardown_one(
        &self,
        endpoint: &str,
        region: &str,
        spec: &SandboxResourceSpec,
        cancel: &dyn CancellationCheck,
    ) -> SandboxResourceOutcome {
        let start = Instant::now();
        let res = self.teardown_call(endpoint, region, spec, cancel).await;
        let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        match res {
            Ok(message) => SandboxResourceOutcome {
                node_id: spec.node_id.clone(),
                label: spec.label.clone(),
                service_kind: Some(spec.service_kind),
                resource_name: spec.resource_name.clone(),
                status: SandboxDeployStatus::Deleted,
                endpoint_ref: Some(spec.resource_name.clone()),
                message,
                duration_ms,
            },
            Err(err) => failed_outcome(spec, SandboxDeployStatus::Failed, err.message, duration_ms),
        }
    }
}

pub(crate) struct HttpResp {
    pub(crate) status: u16,
    pub(crate) body: String,
    pub(crate) latency_ms: u64,
}
