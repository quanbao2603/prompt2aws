//! Acceptance tests for `CORE-P1-2`: pooled `reqwest::Client` reuse & `< 200ms` cancel cutoff.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use p2a_adapters::shared::http_transport::{
    post_json_bounded, validate_and_get_pooled_client, AiHttpConfig, BoundedJsonPost,
};
use p2a_ports::{AtomicCancelFlag, NeverCancelled, PortErrorCategory};
use p2a_security::OutboundNetPolicy;
use reqwest::header::HeaderMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[tokio::test]
async fn pooled_client_reuses_http_connections_and_cancels_inflight_under_200ms() -> TestResult {
    // 1. Keep-alive server counting accepted TCP connections vs HTTP requests.
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let tcp_accepts = Arc::new(AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&tcp_accepts);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            accepts_srv.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                loop {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let body = r#"{"ok":true}"#;
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                                body.len()
                            );
                            if sock.write_all(resp.as_bytes()).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });

    let policy = OutboundNetPolicy::for_loopback_test(addr.port());
    let url = format!("http://{addr}/v1/chat");
    let cfg = AiHttpConfig {
        max_retries: 0,
        ..AiHttpConfig::default()
    };

    for _ in 0..3 {
        let out = post_json_bounded(
            BoundedJsonPost {
                provider_id: "pool-test",
                policy: &policy,
                cfg: &cfg,
                url: &url,
                headers: HeaderMap::new(),
                body: &serde_json::json!({"ping": true}),
            },
            &NeverCancelled,
        )
        .await?;
        assert_eq!(out, r#"{"ok":true}"#);
    }
    assert_eq!(
        tcp_accepts.load(Ordering::SeqCst),
        1,
        "pooled reqwest::Client must reuse 1 TCP/HTTP keep-alive connection across 3 calls"
    );

    // 2. Pooled client also blocks SSRF private/IMDS URLs cleanly.
    let deny_err = validate_and_get_pooled_client(
        &OutboundNetPolicy::cloud_ai_default(),
        "http://169.254.169.254/latest/meta-data/",
        Duration::from_secs(1),
        Duration::from_secs(1),
    )
    .await
    .err()
    .ok_or("expected IMDS SSRF block")?;
    assert_eq!(deny_err.category, PortErrorCategory::PolicyDenied);

    // 3. Stalled server aborts in < 200ms when AtomicCancelFlag fires.
    let accepted = Arc::new(tokio::sync::Notify::new());
    let accepted_srv = Arc::clone(&accepted);
    let stall_release = Arc::new(tokio::sync::Notify::new());
    let stall_release_srv = Arc::clone(&stall_release);
    let stall_listener = TcpListener::bind("127.0.0.1:0").await?;
    let stall_addr = stall_listener.local_addr()?;
    tokio::spawn(async move {
        if let Ok((mut sock, _)) = stall_listener.accept().await {
            let mut b = [0u8; 1024];
            let _ = sock.read(&mut b).await;
            accepted_srv.notify_one();
            stall_release_srv.notified().await;
        }
    });

    let cancel = AtomicCancelFlag::new();
    let cancel_bg = cancel.clone();
    tokio::spawn(async move {
        accepted.notified().await;
        cancel_bg.cancel();
    });

    let stall_policy = OutboundNetPolicy::for_loopback_test(stall_addr.port());
    let stall_url = format!("http://{stall_addr}/v1/chat");
    let err = tokio::time::timeout(
        Duration::from_millis(200),
        post_json_bounded(
            BoundedJsonPost {
                provider_id: "cancel-test",
                policy: &stall_policy,
                cfg: &AiHttpConfig {
                    total_timeout: Duration::from_secs(30),
                    overall_deadline: Duration::from_secs(30),
                    max_retries: 0,
                    ..AiHttpConfig::default()
                },
                url: &stall_url,
                headers: HeaderMap::new(),
                body: &serde_json::json!({"wait": true}),
            },
            &cancel,
        ),
    )
    .await?
    .err()
    .ok_or("expected cancellation error")?;
    stall_release.notify_one();
    assert_eq!(err.category, PortErrorCategory::Cancelled);

    Ok(())
}
