//! HTTP/JSON transport, error mapping, and pure helper methods for `AwsLiveSsoAuthAdapter`.

use std::time::Duration;

use p2a_ports::{
    port_error_codes, AwsSsoAccount, CancellationCheck, PortError, PortErrorCategory, SecretString,
};
use p2a_security::{OutboundNetPolicy, Redactor};
use reqwest::Method;
use serde_json::Value;

use crate::shared::http_transport::{
    read_bounded_response_bytes, send_with_cancel, validate_and_get_pooled_client, SendOutcome,
};

use super::AwsLiveSsoAuthAdapter;

pub(super) const MAX_SSO_RESPONSE_BYTES: usize = 256 * 1024;
pub(super) const OIDC_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub(super) const OIDC_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

impl AwsLiveSsoAuthAdapter {
    pub(super) fn active_policy(&self) -> OutboundNetPolicy {
        self.policy_override
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .unwrap_or_else(OutboundNetPolicy::for_aws_live)
    }

    pub(super) fn oidc_base(&self, sso_region: &str) -> String {
        match self.oidc_endpoint_override.as_deref() {
            Some(base) => base.trim_end_matches('/').to_string(),
            None => format!("https://oidc.{sso_region}.amazonaws.com"),
        }
    }

    pub(super) fn portal_base(&self, sso_region: &str) -> String {
        match self.portal_endpoint_override.as_deref() {
            Some(base) => base.trim_end_matches('/').to_string(),
            None => format!("https://portal.sso.{sso_region}.amazonaws.com"),
        }
    }

    pub(super) fn invalid_resp(msg: impl Into<String>) -> PortError {
        PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            msg.into(),
            false,
        )
    }

    pub(super) async fn http_json(
        &self,
        method: Method,
        url: &str,
        bearer: Option<&SecretString>,
        body: Option<Value>,
        cancel: &dyn CancellationCheck,
    ) -> Result<(u16, Vec<u8>), PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::cancelled());
        }
        let policy = self.active_policy();
        let (_ep, client) = validate_and_get_pooled_client(
            &policy,
            url,
            OIDC_CONNECT_TIMEOUT,
            OIDC_REQUEST_TIMEOUT,
        )
        .await?;
        let mut rb = client
            .request(method, url)
            .header("Accept", "application/json");
        if let Some(tok) = bearer {
            rb = rb.header("x-amz-sso_bearer_token", tok.expose_secret());
        }
        if let Some(json_body) = body {
            rb = rb.json(&json_body);
        }
        let mut resp = match send_with_cancel(rb, OIDC_REQUEST_TIMEOUT, cancel).await {
            SendOutcome::Response(r) => r,
            SendOutcome::Cancelled => return Err(PortError::cancelled()),
            SendOutcome::TimedOut => {
                return Err(PortError::new(
                    port_error_codes::TIMEOUT,
                    PortErrorCategory::Timeout,
                    "AWS SSO request timed out",
                    true,
                ));
            }
            SendOutcome::Transport(err) => {
                let (msg, _) = Redactor::new().redact_text(&err.to_string());
                return Err(PortError::new(
                    port_error_codes::NETWORK_ERROR,
                    PortErrorCategory::Network,
                    format!("AWS SSO network error: {msg}"),
                    true,
                ));
            }
        };
        let status = resp.status().as_u16();
        let bytes =
            read_bounded_response_bytes("aws-sso", &mut resp, MAX_SSO_RESPONSE_BYTES, cancel)
                .await?;
        Ok((status, bytes))
    }

    pub(super) fn parse_json_body(status: u16, bytes: &[u8]) -> Result<Value, PortError> {
        serde_json::from_slice(bytes).map_err(|_| {
            Self::invalid_resp(format!("AWS SSO returned HTTP {status} with invalid JSON"))
        })
    }

    pub(super) fn map_http_error(status: u16, bytes: &[u8]) -> PortError {
        let raw = String::from_utf8_lossy(bytes);
        let (redacted, _) = Redactor::new().redact_text(&raw);
        let snippet: String = redacted.chars().take(180).collect();
        let (code, cat, retryable) = match status {
            401 | 403 => (
                port_error_codes::AUTH_FAILED,
                PortErrorCategory::Auth,
                false,
            ),
            429 => (
                port_error_codes::NETWORK_ERROR,
                PortErrorCategory::RateLimited,
                true,
            ),
            500..=599 => (
                port_error_codes::NETWORK_ERROR,
                PortErrorCategory::Network,
                true,
            ),
            _ => (
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                false,
            ),
        };
        PortError::new(
            code,
            cat,
            format!("AWS SSO HTTP {status}: {snippet}"),
            retryable,
        )
    }

    pub(super) async fn list_accounts_with_token(
        &self,
        sso_region: &str,
        token: &SecretString,
        cancel: &dyn CancellationCheck,
    ) -> Result<Vec<AwsSsoAccount>, PortError> {
        let url = format!(
            "{}/assignment/accounts?max_result=50",
            self.portal_base(sso_region)
        );
        let (st, bytes) = self
            .http_json(Method::GET, &url, Some(token), None, cancel)
            .await?;
        if !(200..300).contains(&st) {
            return Err(Self::map_http_error(st, &bytes));
        }
        let val = Self::parse_json_body(st, &bytes)?;
        let mut accounts = Vec::new();
        if let Some(list) = val.get("accountList").and_then(Value::as_array) {
            for item in list {
                let Some(account_id) = item.get("accountId").and_then(Value::as_str) else {
                    continue;
                };
                accounts.push(AwsSsoAccount {
                    account_id: account_id.to_string(),
                    account_name: item
                        .get("accountName")
                        .and_then(Value::as_str)
                        .unwrap_or(account_id)
                        .to_string(),
                    email_address: item
                        .get("emailAddress")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                });
            }
        }
        Ok(accounts)
    }
}
