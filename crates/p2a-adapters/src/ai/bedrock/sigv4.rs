//! Bedrock endpoint resolution, credential loading, and SigV4 POST signing helpers.

use std::sync::Arc;

use p2a_ports::{
    port_error_codes, PortError, PortErrorCategory, SecretKey, SecretReader, SecretString,
};
use p2a_security::OutboundNetPolicy;
use serde_json::Value;

use crate::shared::aws_sigv4::{
    resolve_aws_credentials_async, sign_aws_request, AwsCredentials, SigV4Request,
};
use crate::shared::http_transport::get_secret_nonblocking;

use super::payload::bedrock_err;

pub(super) fn resolve_bedrock_target_url(
    policy: &OutboundNetPolicy,
    base_endpoint: &str,
    model: &str,
) -> Result<(String, String, String), PortError> {
    resolve_bedrock_action_url(policy, base_endpoint, model, "converse")
}

pub(super) fn resolve_bedrock_action_url(
    policy: &OutboundNetPolicy,
    base_endpoint: &str,
    model: &str,
    action: &str,
) -> Result<(String, String, String), PortError> {
    let url = format!("{base_endpoint}/model/{model}/{action}");
    let validated = policy.validate_url(&url).map_err(|err| {
        bedrock_err(
            port_error_codes::POLICY_DENIED,
            PortErrorCategory::PolicyDenied,
            err.to_string(),
            false,
        )
    })?;

    let default_port = if url.starts_with("https://") { 443 } else { 80 };
    let host_header = if validated.port == default_port {
        validated.host
    } else if validated.host.contains(':') {
        format!("[{}]:{}", validated.host, validated.port)
    } else {
        format!("{}:{}", validated.host, validated.port)
    };
    let canonical_uri = url
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|i| &rest[i..]))
        .unwrap_or("/")
        .replace(':', "%3A");
    Ok((url, host_header, canonical_uri))
}

pub(super) async fn resolve_bedrock_credentials(
    secret_store: &Arc<dyn SecretReader>,
) -> Result<AwsCredentials, PortError> {
    let store_secret =
        get_secret_nonblocking(secret_store, SecretKey::provider_api_key("bedrock")).await?;
    if let Some(ref secret) = store_secret {
        if let Some(creds) = parse_secret_store_aws_creds(secret) {
            return Ok(creds);
        }
    }
    match resolve_aws_credentials_async(None).await {
        Ok(creds) => Ok(creds),
        Err(_) if store_secret.is_some() => Err(bedrock_err(
            port_error_codes::AUTH_FAILED,
            PortErrorCategory::Auth,
            "AWS Bedrock requires SigV4 credentials (set AWS_ACCESS_KEY_ID/AWS_SECRET_ACCESS_KEY, ~/.aws/credentials, or ACCESS_KEY_ID:SECRET_ACCESS_KEY in SecretStore)",
            false,
        )),
        Err(_) => Err(PortError::not_configured(
            "AWS Bedrock credentials not configured; set AWS_ACCESS_KEY_ID/AWS_SECRET_ACCESS_KEY, ~/.aws/credentials, or SecretStore bedrock_api_key",
        )),
    }
}

pub(super) fn sign_bedrock_post(
    creds: &AwsCredentials,
    region: &str,
    host_header: &str,
    canonical_uri: &str,
    body_bytes: &[u8],
) -> Vec<(String, String)> {
    sign_aws_request(
        creds,
        &SigV4Request {
            service: "bedrock",
            region,
            method: "POST",
            host: host_header,
            canonical_uri,
            canonical_query: "",
            payload: body_bytes,
        },
    )
}

fn parse_secret_store_aws_creds(secret: &SecretString) -> Option<AwsCredentials> {
    let raw = secret.expose_secret().trim();
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with('{') {
        let v = serde_json::from_str::<Value>(raw).ok()?;
        let pick = |a: &str, b: &str| {
            v.get(a)
                .or_else(|| v.get(b))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        return Some(AwsCredentials {
            access_key_id: pick("access_key_id", "accessKeyId")?.to_string(),
            secret_access_key: SecretString::new(pick("secret_access_key", "secretAccessKey")?),
            session_token: pick("session_token", "sessionToken").map(SecretString::new),
        });
    }

    let mut parts = raw.splitn(3, ':');
    let ak = parts.next()?.trim();
    let sk = parts.next()?.trim();
    let st = parts
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(SecretString::new);
    (!ak.is_empty() && !sk.is_empty()).then(|| AwsCredentials {
        access_key_id: ak.to_string(),
        secret_access_key: SecretString::new(sk),
        session_token: st,
    })
}
