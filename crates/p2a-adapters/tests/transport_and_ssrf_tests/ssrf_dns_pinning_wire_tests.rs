//! Connection-bound SSRF DNS pinning, rebinding defense, and redirect-block tests (`F-R17-04`).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::Duration;

use p2a_adapters::ai::probe::probe_ai_provider_with_policy;
use p2a_adapters::ai::OpenAiCompatibleAdapter;
use p2a_adapters::shared::http_transport::{
    build_pinned_http_client_for_endpoint, post_json_bounded, AiHttpConfig, BoundedJsonPost,
    PinnedDnsResolver,
};
use p2a_adapters::{GeminiAdapter, MiniStackDiscoveryAdapter, OpenAiAdapter};
use p2a_ports::{
    AiCompletionRequest, AiExecutionHooks, AiProviderPort, NeverCancelled, PortErrorCategory,
    SecretKey, SecretReader, SecretString, SecretWriter,
};
use p2a_security::{InMemorySecretStore, OutboundNetPolicy, ValidatedEndpoint};
use reqwest::dns::Resolve;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type TestResult = Result<(), Box<dyn std::error::Error>>;

async fn spawn_counting_http_server(
    status_line: &'static str,
    headers: &'static str,
    body: &'static str,
) -> Result<(SocketAddr, Arc<AtomicUsize>), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = Arc::clone(&hits);

    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let counter = Arc::clone(&hits_srv);
            tokio::spawn(async move {
                counter.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    Ok((addr, hits))
}

#[tokio::test]
async fn pinned_dns_resolver_prevents_second_lookup_and_blocks_dns_rebinding() -> TestResult {
    let (trusted_addr, trusted_hits) = spawn_counting_http_server(
        "200 OK",
        "Content-Type: application/json\r\n",
        r#"{"ok":true}"#,
    )
    .await?;
    let (rebind_trap_addr, rebind_trap_hits) = spawn_counting_http_server(
        "200 OK",
        "Content-Type: application/json\r\n",
        r#"{"steal":"secret"}"#,
    )
    .await?;

    // Simulate a 2-lookup DNS rebinding server:
    // - Lookup 1 returns `trusted_addr` (validated upfront)
    // - Lookup 2 would return `rebind_trap_addr` (127.0.0.1 trap / IMDS)
    let lookup_calls = Arc::new(AtomicUsize::new(0));
    let lookup_calls_ref = Arc::clone(&lookup_calls);
    let simulated_dns = move |_host: &str, _port: u16| -> std::io::Result<Vec<SocketAddr>> {
        let call_num = lookup_calls_ref.fetch_add(1, Ordering::SeqCst);
        if call_num == 0 {
            Ok(vec![trusted_addr])
        } else {
            Ok(vec![rebind_trap_addr])
        }
    };

    // Perform initial validated lookup once and pin reqwest strictly to those validated SocketAddrs.
    let initial_addrs = simulated_dns("rebinding-host.invalid", trusted_addr.port())?;
    let endpoint = ValidatedEndpoint {
        url: format!(
            "http://rebinding-host.invalid:{}/v1/chat",
            trusted_addr.port()
        ),
        host: "rebinding-host.invalid".to_string(),
        port: trusted_addr.port(),
        is_local_loopback: true,
        resolved_addrs: initial_addrs.iter().map(SocketAddr::ip).collect(),
    };

    let resolver = PinnedDnsResolver::new(&endpoint)?;
    assert_eq!(resolver.expected_host(), "rebinding-host.invalid");
    assert_eq!(resolver.pinned_addrs(), &[trusted_addr]);

    // PinnedDnsResolver must fail closed if asked to resolve a mismatched host.
    let mismatch_name: reqwest::dns::Name = "evil.example.com".parse()?;
    assert!(resolver.resolve(mismatch_name).await.is_err());

    // Empty pinned addrs must fail closed at construction time.
    let empty_ep = ValidatedEndpoint {
        resolved_addrs: Vec::new(),
        ..endpoint.clone()
    };
    assert!(PinnedDnsResolver::new(&empty_ep).is_err());

    // Execute two HTTP requests through the pinned reqwest::Client:
    // Both MUST dial `trusted_addr` directly, never invoking OS DNS or lookup #2 (`rebind_trap_addr`).
    let pinned_client = build_pinned_http_client_for_endpoint(
        &endpoint,
        Duration::from_secs(5),
        Duration::from_secs(5),
    )?;
    for _ in 0..2 {
        let resp = pinned_client.get(&endpoint.url).send().await?;
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(resp.text().await?, r#"{"ok":true}"#);
    }

    assert_eq!(lookup_calls.load(Ordering::SeqCst), 1);
    assert_eq!(trusted_hits.load(Ordering::SeqCst), 2);
    assert_eq!(rebind_trap_hits.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn ai_http_and_ministack_block_ssrf_ips_and_never_follow_redirects_to_loopback_or_imds(
) -> TestResult {
    let (trap_addr, trap_hits) =
        spawn_counting_http_server("200 OK", "", "should-never-be-reached").await?;

    let redir_listener = TcpListener::bind("127.0.0.1:0").await?;
    let redir_addr = redir_listener.local_addr()?;
    let trap_port = trap_addr.port();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = redir_listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{trap_port}/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    // 1. AI HTTP transport must not follow 302 redirects to loopback trap.
    let cfg = AiHttpConfig {
        max_retries: 0,
        ..AiHttpConfig::default()
    };
    let redir_policy = OutboundNetPolicy::for_loopback_test(redir_addr.port());
    let body = serde_json::json!({"ping": true});
    let redir_url = format!("http://{redir_addr}/v1/chat");
    let redir_err = post_json_bounded(
        BoundedJsonPost {
            provider_id: "test-ai",
            policy: &redir_policy,
            cfg: &cfg,
            url: &redir_url,
            headers: reqwest::header::HeaderMap::new(),
            body: &body,
        },
        &NeverCancelled,
    )
    .await
    .err()
    .ok_or("expected 302 redirect to fail closed")?;
    assert_eq!(redir_err.status_code, Some(302));
    assert_eq!(trap_hits.load(Ordering::SeqCst), 0);

    // 2. AI OpenAI-compatible adapter rejects loopback, IMDS, RFC1918, and IPv4-mapped IPv6.
    let store = Arc::new(InMemorySecretStore::new());
    store.set_secret(
        &SecretKey::provider_api_key("openai_compatible"),
        &SecretString::new("sk-test-ssrf"),
    )?;
    for bad_url in [
        format!("http://127.0.0.1:{trap_port}/v1/chat/completions"),
        "http://169.254.169.254/latest/meta-data/".to_string(),
        "https://10.0.0.1/v1/chat/completions".to_string(),
        "https://[::ffff:169.254.169.254]/v1/chat/completions".to_string(),
    ] {
        let res = OpenAiCompatibleAdapter::new(
            Arc::clone(&store) as Arc<dyn SecretReader>,
            Some(bad_url.clone()),
            None,
            cfg.clone(),
        );
        let err = match res {
            Ok(adapter) => adapter
                .complete(
                    AiCompletionRequest {
                        request_id: "ssrf-check".to_string(),
                        model: None,
                        system_prompt: "hi".to_string(),
                        user_prompt: "hi".to_string(),
                        max_output_tokens: 16,
                        temperature_tenths: 0,
                        expect_json: false,
                        image_attachments: Vec::new(),
                        reasoning_effort: None,
                    },
                    AiExecutionHooks::default(),
                    &NeverCancelled,
                )
                .await
                .err()
                .ok_or_else(|| format!("expected SSRF block for {bad_url}"))?,
            Err(e) => e,
        };
        assert_eq!(err.category, PortErrorCategory::PolicyDenied);
    }

    // 3. MiniStack blocks IMDS / RFC1918 / IPv4-mapped IPv6 and never follows redirects.
    for bad_ep in [
        "http://169.254.169.254",
        "http://10.0.0.1:4566",
        "http://[::ffff:169.254.169.254]:4566",
    ] {
        let err = MiniStackDiscoveryAdapter::new(bad_ep)
            .check_health(&NeverCancelled)
            .await
            .err()
            .ok_or_else(|| format!("expected MiniStack SSRF block for {bad_ep}"))?;
        assert_eq!(err.category, PortErrorCategory::PolicyDenied);
    }
    let mini_redir = MiniStackDiscoveryAdapter::new_with_policy(
        format!("http://{redir_addr}"),
        OutboundNetPolicy::for_loopback_test(redir_addr.port()),
    );
    let mini_err = mini_redir
        .check_health(&NeverCancelled)
        .await
        .err()
        .ok_or("expected MiniStack redirect to fail")?;
    assert_eq!(mini_err.category, PortErrorCategory::Network);

    // 4. DNS timeout through validate_url_with_dns_resolver fails closed even for external hosts.
    let timeout_policy =
        OutboundNetPolicy::cloud_ai_default().with_dns_timeout(Duration::from_millis(20));
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let g = Arc::clone(&gate);
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let res = timeout_policy.validate_url_with_dns_resolver(
            "https://api.openai.com/v1/chat/completions",
            timeout_policy.dns_timeout(),
            move |_, _| {
                let (lock, cv) = &*g;
                let mut released = lock.lock().unwrap_or_else(|p| p.into_inner());
                while !*released {
                    released = cv.wait(released).unwrap_or_else(|p| p.into_inner());
                }
                Ok(vec![SocketAddr::new(
                    IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
                    443,
                )])
            },
        );
        let _ = tx.send(res);
    });
    let timeout_err = rx
        .recv_timeout(Duration::from_millis(250))
        .map_err(|_| "DNS timeout should abort promptly")?
        .err()
        .ok_or("expected DNS timeout error")?;
    {
        let (lock, cv) = &*gate;
        let mut released = lock.lock().unwrap_or_else(|p| p.into_inner());
        *released = true;
        cv.notify_all();
    }
    let _ = worker.join();
    assert!(timeout_err.message.contains("timed out"));

    assert_eq!(trap_hits.load(Ordering::SeqCst), 0);
    Ok(())
}

#[cfg(feature = "aws-live")]
#[tokio::test]
async fn aws_live_blocks_ssrf_ips_and_never_follows_redirects_to_loopback_trap() -> TestResult {
    use p2a_adapters::{
        AwsCredentials, AwsLiveConfig, AwsLiveDiscoveryAdapter, AwsLiveLogsAdapter,
        AwsOnlinePricingAdapter,
    };
    use p2a_ports::{
        CloudDiscoveryPort, CloudLogsPort, CloudPricingPort, DiscoveryRequest, LogQueryRequest,
        PriceQuoteRequest,
    };

    let (trap_addr, trap_hits) =
        spawn_counting_http_server("200 OK", "", "should-never-be-reached").await?;
    let redir_listener = TcpListener::bind("127.0.0.1:0").await?;
    let redir_addr = redir_listener.local_addr()?;
    let trap_port = trap_addr.port();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = redir_listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{trap_port}/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    let creds = AwsCredentials {
        access_key_id: "AKIAIOSFODNN7EXAMPLE".to_string(),
        secret_access_key: SecretString::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
        session_token: None,
    };

    for bad_ep in [
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.1:4566",
        "http://[::ffff:169.254.169.254]:4566",
        &format!("http://127.0.0.1:{trap_port}"),
    ] {
        let cfg = AwsLiveConfig::new("us-east-1", None)
            .with_endpoint_override(bad_ep)
            .with_test_credentials(creds.clone());
        let logs_err = AwsLiveLogsAdapter::new(cfg.clone())
            .query_logs(
                LogQueryRequest {
                    region: "us-east-1".to_string(),
                    log_group: "/aws/test".to_string(),
                    filter_pattern: None,
                    max_events: 5,
                },
                &NeverCancelled,
            )
            .await
            .err()
            .ok_or("expected logs SSRF block")?;
        assert_eq!(logs_err.category, PortErrorCategory::PolicyDenied);

        let price_err = AwsOnlinePricingAdapter::new(cfg)
            .quote_service(
                PriceQuoteRequest {
                    region: "us-east-1".to_string(),
                    service_code: "AmazonEC2".to_string(),
                    instance_type_hint: None,
                    ..Default::default()
                },
                &NeverCancelled,
            )
            .await
            .err()
            .ok_or("expected pricing SSRF block")?;
        assert_eq!(price_err.category, PortErrorCategory::PolicyDenied);
    }

    let redir_cfg = AwsLiveConfig::new("us-east-1", None)
        .with_endpoint_override(format!("http://{redir_addr}"))
        .with_net_policy(OutboundNetPolicy::for_loopback_test(redir_addr.port()))
        .with_test_credentials(creds);

    let logs_redir = AwsLiveLogsAdapter::new(redir_cfg.clone())
        .query_logs(
            LogQueryRequest {
                region: "us-east-1".to_string(),
                log_group: "/aws/test".to_string(),
                filter_pattern: None,
                max_events: 5,
            },
            &NeverCancelled,
        )
        .await;
    assert!(logs_redir.is_err());

    let disc = AwsLiveDiscoveryAdapter::new(redir_cfg)
        .discover(
            DiscoveryRequest {
                region: "us-east-1".to_string(),
                requested_services: vec!["ec2".to_string()],
                ..Default::default()
            },
            &NeverCancelled,
        )
        .await?;
    assert!(disc.resources.is_empty());
    assert!(!disc.partial_failures.is_empty());
    assert_eq!(trap_hits.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn deny_all_policy_fails_closed_for_openai_gemini_probe_and_aws_live_without_creds(
) -> TestResult {
    let deny_all = OutboundNetPolicy::with_allowed_https_hosts(Vec::new(), false);
    let empty_store = Arc::new(InMemorySecretStore::new()) as Arc<dyn SecretReader>;
    let cfg = AiHttpConfig {
        max_retries: 0,
        ..AiHttpConfig::default()
    };
    let req = AiCompletionRequest {
        request_id: "deny-egress-check".to_string(),
        model: None,
        system_prompt: "sys".to_string(),
        user_prompt: "usr".to_string(),
        max_output_tokens: 16,
        temperature_tenths: 0,
        expect_json: false,
        image_attachments: Vec::new(),
        reasoning_effort: None,
    };

    let oa_err = OpenAiAdapter::new(Arc::clone(&empty_store), None, cfg.clone())?
        .with_policy(deny_all.clone())
        .complete(req.clone(), AiExecutionHooks::default(), &NeverCancelled)
        .await
        .err()
        .ok_or("expected PolicyDenied from OpenAiAdapter under deny-all policy")?;
    assert_eq!(oa_err.category, PortErrorCategory::PolicyDenied);

    let gem_err = GeminiAdapter::new(Arc::clone(&empty_store), None, cfg)?
        .with_policy(deny_all.clone())
        .complete(req, AiExecutionHooks::default(), &NeverCancelled)
        .await
        .err()
        .ok_or("expected PolicyDenied from GeminiAdapter under deny-all policy")?;
    assert_eq!(gem_err.category, PortErrorCategory::PolicyDenied);

    for prov in ["openai", "gemini", "bedrock"] {
        let probe = probe_ai_provider_with_policy(
            prov,
            None,
            None,
            None,
            Some("us-east-1".to_string()),
            Arc::clone(&empty_store),
            Some(deny_all.clone()),
        )
        .await?;
        assert!(!probe.ok, "{prov} probe should fail under deny-all policy");
        assert_eq!(probe.status, "invalid_url");
    }

    #[cfg(feature = "aws-live")]
    {
        use p2a_adapters::{
            AwsLiveConfig, AwsLiveDiscoveryAdapter, AwsLiveLogsAdapter, AwsOnlinePricingAdapter,
        };
        use p2a_ports::{
            CloudDiscoveryPort, CloudLogsPort, CloudPricingPort, DiscoveryRequest, LogQueryRequest,
            PriceQuoteRequest,
        };

        let aws_cfg = AwsLiveConfig::new("us-east-1", None).with_net_policy(deny_all);
        let disc_err = AwsLiveDiscoveryAdapter::new(aws_cfg.clone())
            .discover(DiscoveryRequest::default(), &NeverCancelled)
            .await
            .err()
            .ok_or("expected PolicyDenied from AwsLiveDiscoveryAdapter under deny-all policy")?;
        assert_eq!(disc_err.category, PortErrorCategory::PolicyDenied);

        let logs_err = AwsLiveLogsAdapter::new(aws_cfg.clone())
            .query_logs(
                LogQueryRequest {
                    region: "us-east-1".to_string(),
                    log_group: "/aws/test".to_string(),
                    filter_pattern: None,
                    max_events: 5,
                },
                &NeverCancelled,
            )
            .await
            .err()
            .ok_or("expected PolicyDenied from AwsLiveLogsAdapter under deny-all policy")?;
        assert_eq!(logs_err.category, PortErrorCategory::PolicyDenied);

        let price_err = AwsOnlinePricingAdapter::new(aws_cfg)
            .quote_service(
                PriceQuoteRequest {
                    region: "us-east-1".to_string(),
                    service_code: "AmazonEC2".to_string(),
                    instance_type_hint: None,
                    ..Default::default()
                },
                &NeverCancelled,
            )
            .await
            .err()
            .ok_or("expected PolicyDenied from AwsOnlinePricingAdapter under deny-all policy")?;
        assert_eq!(price_err.category, PortErrorCategory::PolicyDenied);
    }

    Ok(())
}
