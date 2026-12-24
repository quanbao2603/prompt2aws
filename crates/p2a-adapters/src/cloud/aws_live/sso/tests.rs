use std::sync::{Arc, RwLock};

use p2a_ports::{
    AwsSsoAuthPort, AwsSsoPollOutcome, AwsSsoStartRequest, EntropySourcePort, NeverCancelled,
    PortError, PortErrorCategory,
};
use p2a_security::OutboundNetPolicy;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::AwsLiveSsoAuthAdapter;

#[derive(Debug, Default)]
struct CountingEntropy;

impl EntropySourcePort for CountingEntropy {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), PortError> {
        for (i, b) in dest.iter_mut().enumerate() {
            *b = (i as u8).wrapping_add(1);
        }
        Ok(())
    }

    fn random_nonce_128(&self) -> Result<[u8; 16], PortError> {
        Ok(*b"0123456789abcdef")
    }
}

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[tokio::test]
async fn aws_sso_device_auth_wire_flow_masks_and_clears_ram_credentials() -> TestResult {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .ok()
        .ok_or("failed to bind loopback listener")?;
    let addr = listener.local_addr().ok().ok_or("missing local addr")?;
    let polls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let polls_srv = Arc::clone(&polls);

    tokio::spawn(async move {
        for _ in 0..7 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first_line = req.lines().next().unwrap_or_default();
            let path = first_line.split_whitespace().nth(1).unwrap_or("/");
            let (status, body) = if path.ends_with("/client/register") {
                (
                    "200 OK",
                    r#"{"clientId":"cid-1","clientSecret":"csec-1"}"#.to_string(),
                )
            } else if path.ends_with("/device_authorization") {
                (
                    "200 OK",
                    r#"{"deviceCode":"dcode-1","userCode":"AB-CD","verificationUri":"https://device.sso.us-east-1.amazonaws.com/","verificationUriComplete":"https://device.sso.us-east-1.amazonaws.com/?user_code=AB-CD","expiresIn":600,"interval":2}"#.to_string(),
                )
            } else if path.ends_with("/token") {
                let p = polls_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if p == 0 {
                    (
                        "400 Bad Request",
                        r#"{"error":"authorization_pending"}"#.to_string(),
                    )
                } else {
                    (
                        "200 OK",
                        r#"{"accessToken":"tok-abc","tokenType":"Bearer"}"#.to_string(),
                    )
                }
            } else if path.contains("/assignment/accounts") {
                assert!(req.contains("x-amz-sso_bearer_token: tok-abc"));
                (
                    "200 OK",
                    r#"{"accountList":[{"accountId":"123456789012","accountName":"Prod","emailAddress":"ops@example.com"}]}"#
                        .to_string(),
                )
            } else if path.contains("/assignment/roles") {
                assert!(req.contains("x-amz-sso_bearer_token: tok-abc"));
                (
                    "200 OK",
                    r#"{"roleList":[{"roleName":"AdministratorAccess","accountId":"123456789012"}]}"#
                        .to_string(),
                )
            } else if path.contains("/federation/credentials") {
                assert!(req.contains("x-amz-sso_bearer_token: tok-abc"));
                (
                    "200 OK",
                    r#"{"roleCredentials":{"accessKeyId":"ASIA12345678WXYZ","secretAccessKey":"super-secret-key","sessionToken":"super-session-token","expiration":1893456000000}}"#
                        .to_string(),
                )
            } else {
                ("404 Not Found", "{}".to_string())
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    let base = format!("http://{addr}");
    let policy = OutboundNetPolicy::for_loopback_test(addr.port());
    let adapter = AwsLiveSsoAuthAdapter::new(
        Arc::new(RwLock::new(Some(policy))),
        Arc::new(CountingEntropy),
    )
    .with_endpoint_overrides(base.clone(), base);

    assert!(adapter.is_available());
    let started = adapter
        .start_device_auth(
            AwsSsoStartRequest {
                start_url: "https://d-1234567890.awsapps.com/start".to_string(),
                sso_region: "us-east-1".to_string(),
            },
            &NeverCancelled,
        )
        .await?;
    assert_eq!(started.user_code, "AB-CD");
    assert_eq!(started.interval_secs, 2);

    let pending = adapter
        .poll_device_auth(&started.device_session_id, &NeverCancelled)
        .await?;
    assert_eq!(pending, AwsSsoPollOutcome::Pending { interval_secs: 5 });

    let auth = adapter
        .poll_device_auth(&started.device_session_id, &NeverCancelled)
        .await?;
    let AwsSsoPollOutcome::Authorized { accounts } = auth else {
        return Err("expected Authorized".into());
    };
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].account_id, "123456789012");

    let roles = adapter
        .list_account_roles(&started.device_session_id, "123456789012", &NeverCancelled)
        .await?;
    assert_eq!(roles.len(), 1);
    assert_eq!(roles[0].role_name, "AdministratorAccess");

    let grant = adapter
        .assume_role_credentials(
            &started.device_session_id,
            "123456789012",
            "AdministratorAccess",
            &NeverCancelled,
        )
        .await?;
    assert_eq!(grant.access_key_id_masked, "ASIA••••WXYZ");
    assert!(!format!("{grant:?}").contains("ASIA12345678WXYZ"));
    assert!(!format!("{grant:?}").contains("super-secret-key"));

    let resolved = adapter.resolve_session_credentials(&grant.aws_session_id)?;
    assert_eq!(resolved.access_key_id, "ASIA12345678WXYZ");
    assert_eq!(
        resolved.secret_access_key.expose_secret(),
        "super-secret-key"
    );
    assert_eq!(
        resolved.session_token.as_ref().map(|t| t.expose_secret()),
        Some("super-session-token")
    );

    adapter.clear_session(&grant.aws_session_id);
    let err = adapter
        .resolve_session_credentials(&grant.aws_session_id)
        .err()
        .ok_or("expected error after clear_session")?;
    assert_eq!(err.category, PortErrorCategory::Auth);
    Ok(())
}

#[test]
fn aws_sso_pure_validators_reject_injection_and_bad_inputs() {
    assert!(p2a_ports::validate_aws_sso_start_url("https://d-12345.awsapps.com/start").is_ok());
    assert!(p2a_ports::validate_aws_sso_start_url("http://d-12345.awsapps.com/start").is_err());
    assert!(p2a_ports::validate_aws_sso_start_url("https://user@evil.com/start").is_err());
    assert!(p2a_ports::validate_aws_region_slug("us-east-1").is_ok());
    assert!(p2a_ports::validate_aws_region_slug("us-east-1.amazonaws.com/evil").is_err());
    assert!(p2a_ports::validate_aws_account_id("123456789012").is_ok());
    assert!(p2a_ports::validate_aws_account_id("12345").is_err());
    assert_eq!(
        p2a_ports::mask_access_key_id("ASIA12345678WXYZ"),
        "ASIA••••WXYZ"
    );
    assert_eq!(p2a_ports::mask_access_key_id("short"), "••••");
}
