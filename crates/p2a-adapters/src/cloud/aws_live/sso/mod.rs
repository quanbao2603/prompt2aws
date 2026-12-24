//! Read-only AWS IAM Identity Center (SSO) OIDC Device Authorization adapter
//! (`AwsLiveSsoAuthAdapter`) with DNS-pinned SSRF-hardened HTTP and RAM-only role sessions.

use std::sync::{Arc, RwLock};

use p2a_ports::{
    mask_access_key_id, validate_aws_account_id, validate_aws_region_slug,
    validate_aws_sso_start_url, AwsSsoAuthPort, AwsSsoCredentialsGrant, AwsSsoDeviceAuth,
    AwsSsoPollOutcome, AwsSsoRole, AwsSsoStartRequest, BoxFuture, CancellationCheck, ClockPort,
    EntropySourcePort, EphemeralAwsCredentials, PortError, SecretString,
};
use p2a_security::OutboundNetPolicy;
use reqwest::Method;
use serde_json::{json, Value};

use crate::shared::aws_sigv4::AwsCredentials;

use crate::cloud::aws_live::client::aws_percent_encode;
use session_store::{PendingDevice, SsoSessionStore};

mod http;
mod session_store;

const DEVICE_GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:device_code";
const DEFAULT_PENDING_INTERVAL_SECS: u64 = 5;

/// Outbound `AwsSsoAuthPort` implementing AWS IAM Identity Center OIDC Device Authorization
/// and keeping temporary STS role credentials strictly in process RAM.
#[derive(Clone)]
pub struct AwsLiveSsoAuthAdapter {
    pub(super) policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
    entropy: Arc<dyn EntropySourcePort>,
    sessions: Arc<SsoSessionStore>,
    pub(super) oidc_endpoint_override: Option<String>,
    pub(super) portal_endpoint_override: Option<String>,
}

impl std::fmt::Debug for AwsLiveSsoAuthAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AwsLiveSsoAuthAdapter").finish()
    }
}

impl AwsLiveSsoAuthAdapter {
    pub fn new(
        policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
        entropy: Arc<dyn EntropySourcePort>,
    ) -> Self {
        Self {
            policy_override,
            entropy,
            sessions: Arc::new(SsoSessionStore::with_clock(None)),
            oidc_endpoint_override: None,
            portal_endpoint_override: None,
        }
    }

    pub fn with_clock(mut self, clock: Arc<dyn ClockPort>) -> Self {
        self.sessions = Arc::new(SsoSessionStore::with_clock(Some(clock)));
        self
    }

    #[cfg(test)]
    pub fn with_endpoint_overrides(
        mut self,
        oidc_endpoint: impl Into<String>,
        portal_endpoint: impl Into<String>,
    ) -> Self {
        self.oidc_endpoint_override = Some(oidc_endpoint.into());
        self.portal_endpoint_override = Some(portal_endpoint.into());
        self
    }

    fn random_hex_id(&self) -> Result<String, PortError> {
        let mut buf = [0u8; 32];
        self.entropy.fill_bytes(&mut buf)?;
        Ok(hex::encode(buf))
    }

    /// Converts a RAM-only [`EphemeralAwsCredentials`] into SigV4 [`AwsCredentials`].
    pub fn to_sigv4_credentials(creds: &EphemeralAwsCredentials) -> AwsCredentials {
        AwsCredentials {
            access_key_id: creds.access_key_id.clone(),
            secret_access_key: creds.secret_access_key.clone(),
            session_token: creds.session_token.clone(),
        }
    }
}

impl AwsSsoAuthPort for AwsLiveSsoAuthAdapter {
    fn is_available(&self) -> bool {
        true
    }

    fn start_device_auth<'a>(
        &'a self,
        req: AwsSsoStartRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AwsSsoDeviceAuth, PortError>> {
        Box::pin(async move {
            let start_url = validate_aws_sso_start_url(&req.start_url)?;
            let sso_region = validate_aws_region_slug(&req.sso_region)?;
            let base = self.oidc_base(&sso_region);

            let (st, body) = self
                .http_json(
                    Method::POST,
                    &format!("{base}/client/register"),
                    None,
                    Some(json!({"clientName": "prompt2aws-local", "clientType": "public"})),
                    cancel,
                )
                .await?;
            if !(200..300).contains(&st) {
                return Err(Self::map_http_error(st, &body));
            }
            let reg = Self::parse_json_body(st, &body)?;
            let client_id = reg
                .get("clientId")
                .and_then(Value::as_str)
                .ok_or_else(|| Self::invalid_resp("AWS SSO client/register missing clientId"))?
                .to_string();
            let client_secret =
                SecretString::new(reg.get("clientSecret").and_then(Value::as_str).ok_or_else(
                    || Self::invalid_resp("AWS SSO client/register missing clientSecret"),
                )?);

            let (st2, body2) = self
                .http_json(
                    Method::POST,
                    &format!("{base}/device_authorization"),
                    None,
                    Some(json!({
                        "clientId": client_id,
                        "clientSecret": client_secret.expose_secret(),
                        "startUrl": start_url
                    })),
                    cancel,
                )
                .await?;
            if !(200..300).contains(&st2) {
                return Err(Self::map_http_error(st2, &body2));
            }
            let d = Self::parse_json_body(st2, &body2)?;
            let str_field = |k: &str| -> Result<String, PortError> {
                d.get(k)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| Self::invalid_resp(format!("AWS SSO missing '{k}'")))
            };
            let device_code = SecretString::new(str_field("deviceCode")?);
            let user_code = str_field("userCode")?;
            let verification_uri = str_field("verificationUri")?;
            let verification_uri_complete = d
                .get("verificationUriComplete")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| verification_uri.clone());
            let expires_in_secs = d.get("expiresIn").and_then(Value::as_u64).unwrap_or(600);
            let interval_secs = d
                .get("interval")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_PENDING_INTERVAL_SECS)
                .max(1);
            let device_session_id = self.random_hex_id()?;
            let now = self.sessions.now_secs();
            self.sessions.insert_pending(
                device_session_id.clone(),
                PendingDevice {
                    client_id,
                    client_secret,
                    device_code,
                    sso_region,
                    expires_at_epoch_secs: now.saturating_add(expires_in_secs),
                    access_token: None,
                },
            );
            Ok(AwsSsoDeviceAuth {
                device_session_id,
                user_code,
                verification_uri,
                verification_uri_complete,
                expires_in_secs,
                interval_secs,
            })
        })
    }

    fn poll_device_auth<'a>(
        &'a self,
        device_session_id: &'a str,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AwsSsoPollOutcome, PortError>> {
        Box::pin(async move {
            let (client_id, client_secret, device_code, sso_region) =
                self.sessions.pending_poll_inputs(device_session_id)?;
            let (status, bytes) = self
                .http_json(
                    Method::POST,
                    &format!("{}/token", self.oidc_base(&sso_region)),
                    None,
                    Some(json!({
                        "clientId": client_id,
                        "clientSecret": client_secret.expose_secret(),
                        "grantType": DEVICE_GRANT_TYPE,
                        "deviceCode": device_code.expose_secret()
                    })),
                    cancel,
                )
                .await?;
            if (200..300).contains(&status) {
                let parsed = Self::parse_json_body(status, &bytes)?;
                let access_token = parsed
                    .get("accessToken")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        Self::invalid_resp("AWS SSO token response missing accessToken")
                    })?
                    .to_string();
                let secret_token = SecretString::new(access_token);
                self.sessions
                    .set_access_token(device_session_id, secret_token.clone());
                let accounts = self
                    .list_accounts_with_token(&sso_region, &secret_token, cancel)
                    .await?;
                return Ok(AwsSsoPollOutcome::Authorized { accounts });
            }
            let err_val = Self::parse_json_body(status, &bytes).ok();
            let oauth_err = err_val
                .as_ref()
                .and_then(|v| v.get("error"))
                .and_then(Value::as_str)
                .unwrap_or("");
            match oauth_err {
                "authorization_pending" => Ok(AwsSsoPollOutcome::Pending {
                    interval_secs: DEFAULT_PENDING_INTERVAL_SECS,
                }),
                "slow_down" => Ok(AwsSsoPollOutcome::Pending { interval_secs: 10 }),
                "expired_token" | "access_denied" => {
                    self.sessions.remove_pending(device_session_id);
                    Ok(AwsSsoPollOutcome::Expired)
                }
                _ => Err(Self::map_http_error(status, &bytes)),
            }
        })
    }

    fn list_account_roles<'a>(
        &'a self,
        device_session_id: &'a str,
        account_id: &'a str,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<Vec<AwsSsoRole>, PortError>> {
        Box::pin(async move {
            let account_id = validate_aws_account_id(account_id)?;
            let (sso_region, token) = self.sessions.bearer_for_device(device_session_id)?;
            let url = format!(
                "{}/assignment/roles?account_id={account_id}&max_result=50",
                self.portal_base(&sso_region)
            );
            let (st, bytes) = self
                .http_json(Method::GET, &url, Some(&token), None, cancel)
                .await?;
            if !(200..300).contains(&st) {
                return Err(Self::map_http_error(st, &bytes));
            }
            let val = Self::parse_json_body(st, &bytes)?;
            let mut roles = Vec::new();
            if let Some(list) = val.get("roleList").and_then(Value::as_array) {
                for item in list {
                    if let Some(name) = item.get("roleName").and_then(Value::as_str) {
                        roles.push(AwsSsoRole {
                            account_id: account_id.clone(),
                            role_name: name.to_string(),
                        });
                    }
                }
            }
            Ok(roles)
        })
    }

    fn assume_role_credentials<'a>(
        &'a self,
        device_session_id: &'a str,
        account_id: &'a str,
        role_name: &'a str,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AwsSsoCredentialsGrant, PortError>> {
        Box::pin(async move {
            let account_id = validate_aws_account_id(account_id)?;
            let trimmed_role = role_name.trim();
            if trimmed_role.is_empty() || trimmed_role.len() > 256 {
                return Err(PortError::invalid_input("invalid AWS SSO role name"));
            }
            let (sso_region, token) = self.sessions.bearer_for_device(device_session_id)?;
            let url = format!(
                "{}/federation/credentials?account_id={account_id}&role_name={}",
                self.portal_base(&sso_region),
                aws_percent_encode(trimmed_role)
            );
            let (st, bytes) = self
                .http_json(Method::GET, &url, Some(&token), None, cancel)
                .await?;
            if !(200..300).contains(&st) {
                return Err(Self::map_http_error(st, &bytes));
            }
            let val = Self::parse_json_body(st, &bytes)?;
            let rc = val.get("roleCredentials").ok_or_else(|| {
                Self::invalid_resp("AWS SSO credentials response missing roleCredentials")
            })?;
            let ak = rc
                .get("accessKeyId")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| Self::invalid_resp("AWS SSO missing accessKeyId"))?;
            let sk = rc
                .get("secretAccessKey")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| Self::invalid_resp("AWS SSO missing secretAccessKey"))?;
            let st_tok = rc
                .get("sessionToken")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(SecretString::new);
            let expiration_ms = rc.get("expiration").and_then(Value::as_u64).unwrap_or(0);
            let expires_at_epoch_secs = if expiration_ms >= 1000 {
                expiration_ms / 1000
            } else {
                self.sessions.now_secs().saturating_add(3600)
            };
            let aws_session_id = self.random_hex_id()?;
            let masked = mask_access_key_id(ak);
            let creds = EphemeralAwsCredentials {
                access_key_id: ak.to_string(),
                secret_access_key: SecretString::new(sk),
                session_token: st_tok,
            };
            self.sessions
                .insert_role_session(aws_session_id.clone(), expires_at_epoch_secs, creds);
            Ok(AwsSsoCredentialsGrant {
                aws_session_id,
                account_id,
                role_name: trimmed_role.to_string(),
                access_key_id_masked: masked,
                expires_at_epoch_secs,
            })
        })
    }

    fn resolve_session_credentials(
        &self,
        aws_session_id: &str,
    ) -> Result<EphemeralAwsCredentials, PortError> {
        self.sessions.resolve_role_session(aws_session_id)
    }

    fn clear_session(&self, session_id: &str) {
        self.sessions.clear_session(session_id);
    }
}

#[cfg(test)]
mod tests;
