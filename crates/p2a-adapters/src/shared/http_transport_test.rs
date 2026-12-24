#![cfg(test)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use p2a_ports::{
    AiRetryAttemptEvent, AiRetryObserver, AtomicCancelFlag, CancellationCheck, NeverCancelled,
    PortError, PortErrorCategory,
};
use p2a_security::OutboundNetPolicy;
use reqwest::header::HeaderMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{post_json_bounded_with_observer, AiHttpConfig, BoundedJsonPost};

struct VecObserver(Mutex<Vec<AiRetryAttemptEvent>>);

impl AiRetryObserver for VecObserver {
    fn on_retry(&self, ev: &AiRetryAttemptEvent) {
        if let Ok(mut g) = self.0.lock() {
            g.push(ev.clone());
        }
    }
}

async fn spawn_srv(
    stall_gate: Option<Arc<tokio::sync::Notify>>,
    reply: &'static str,
) -> Result<std::net::SocketAddr, Box<dyn std::error::Error>> {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = l.local_addr()?;
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let gate = stall_gate.clone();
            tokio::spawn(async move {
                let mut b = [0u8; 1024];
                let _ = s.read(&mut b).await;
                if let Some(gate) = gate {
                    gate.notified().await;
                }
                if !reply.is_empty() {
                    let _ = s.write_all(reply.as_bytes()).await;
                }
            });
        }
    });
    Ok(addr)
}

async fn call_post(
    addr: std::net::SocketAddr,
    cfg: &AiHttpConfig,
    cancel: &dyn CancellationCheck,
    obs: Option<&dyn AiRetryObserver>,
) -> Result<PortError, Box<dyn std::error::Error>> {
    let policy = OutboundNetPolicy::for_loopback_test(addr.port());
    let (url, body) = (
        format!("http://{addr}/v1/chat"),
        serde_json::json!({"ok": true}),
    );
    post_json_bounded_with_observer(
        BoundedJsonPost {
            provider_id: "test",
            policy: &policy,
            cfg,
            url: &url,
            headers: HeaderMap::new(),
            body: &body,
        },
        cancel,
        obs,
    )
    .await
    .err()
    .ok_or_else(|| "expected error".into())
}

#[tokio::test]
async fn retry_observer_emits_sequence_clamps_retry_after_cancels_sleep_and_skips_4xx(
) -> Result<(), Box<dyn std::error::Error>> {
    let addr503 = spawn_srv(
        None,
        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 10\r\nConnection: close\r\n\r\nsecretbody",
    )
    .await?;
    let obs = VecObserver(Mutex::new(Vec::new()));
    let cfg = AiHttpConfig {
        retry_base_delay: Duration::from_millis(5),
        max_retries: 4,
        ..AiHttpConfig::default()
    };
    let err = call_post(addr503, &cfg, &NeverCancelled, Some(&obs)).await?;
    assert!(err.message.contains("5/5 attempts"));
    let events = obs.0.lock().map(|g| g.clone()).unwrap_or_default();
    assert_eq!(
        events
            .iter()
            .map(|e| (e.attempt, e.max_attempts, e.status_code))
            .collect::<Vec<_>>(),
        vec![
            (1, 5, Some(503)),
            (2, 5, Some(503)),
            (3, 5, Some(503)),
            (4, 5, Some(503))
        ]
    );
    assert!(events.iter().all(|e| !e.message.contains("secretbody")));

    for reply in [
        "HTTP/1.1 400 Bad Request\r\nContent-Length: 3\r\nConnection: close\r\n\r\nbad",
        "HTTP/1.1 401 Unauthorized\r\nContent-Length: 4\r\nConnection: close\r\n\r\nauth",
        "HTTP/1.1 403 Forbidden\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndeny",
    ] {
        let addr4xx = spawn_srv(None, reply).await?;
        let obs4 = VecObserver(Mutex::new(Vec::new()));
        let _ = call_post(addr4xx, &cfg, &NeverCancelled, Some(&obs4)).await?;
        assert!(obs4.0.lock().map(|g| g.is_empty()).unwrap_or(false));
    }

    // Retry-After: 90 is clamped to 15_000ms and sleep cancels immediately when flagged.
    let addr429 = spawn_srv(
        None,
        "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 90\r\nContent-Length: 4\r\nConnection: close\r\n\r\nslow",
    )
    .await?;
    let cancel = AtomicCancelFlag::new();
    let flag = cancel.clone();
    struct CaptureAndCancel(AtomicCancelFlag, Mutex<Vec<u64>>);
    impl AiRetryObserver for CaptureAndCancel {
        fn on_retry(&self, ev: &AiRetryAttemptEvent) {
            if let Ok(mut g) = self.1.lock() {
                g.push(ev.delay_ms);
            }
            self.0.cancel();
        }
    }
    let cap = CaptureAndCancel(flag, Mutex::new(Vec::new()));
    let cfg_ra = AiHttpConfig {
        retry_base_delay: Duration::from_millis(5),
        max_retries: 2,
        ..AiHttpConfig::default()
    };
    let cerr = call_post(addr429, &cfg_ra, &cancel, Some(&cap)).await?;
    assert_eq!(cerr.category, PortErrorCategory::Cancelled);
    assert_eq!(
        cap.1.lock().map(|g| g.clone()).unwrap_or_default(),
        vec![15_000]
    );
    Ok(())
}

#[tokio::test]
async fn overall_deadline_clamps_slow_attempt_and_fast_fails_before_excess_backoff(
) -> Result<(), Box<dyn std::error::Error>> {
    let stall_gate = Arc::new(tokio::sync::Notify::new());
    let stall = spawn_srv(Some(Arc::clone(&stall_gate)), "").await?;
    let err = tokio::time::timeout(
        Duration::from_secs(1),
        call_post(
            stall,
            &AiHttpConfig {
                total_timeout: Duration::from_secs(10),
                overall_deadline: Duration::from_millis(120),
                max_retries: 2,
                retry_base_delay: Duration::from_millis(10),
                ..AiHttpConfig::default()
            },
            &NeverCancelled,
            None,
        ),
    )
    .await??;
    stall_gate.notify_waiters();
    assert_eq!(err.category, PortErrorCategory::Timeout);
    assert!(err.message.contains("request deadline exceeded"));

    let retry = spawn_srv(
        None,
        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy",
    )
    .await?;
    let err2 = tokio::time::timeout(
        Duration::from_millis(250),
        call_post(
            retry,
            &AiHttpConfig {
                overall_deadline: Duration::from_millis(150),
                retry_base_delay: Duration::from_millis(450),
                max_retries: 3,
                ..AiHttpConfig::default()
            },
            &NeverCancelled,
            None,
        ),
    )
    .await??;
    assert_eq!(err2.category, PortErrorCategory::Timeout);
    assert!(err2.message.contains("request deadline exceeded"));
    Ok(())
}
