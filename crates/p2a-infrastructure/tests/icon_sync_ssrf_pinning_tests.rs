//! Connection-bound SSRF DNS pinning and redirect revalidation tests for `icon_sync::net` (`F-R17-04`).

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

use p2a_infrastructure::icon_sync::net::{
    fetch_https_bounded, fetch_with_policy_and_dns_bounded, PinnedUreqResolver,
};
use p2a_ports::{NeverCancelled, PortErrorCategory};
use p2a_security::{OutboundNetPolicy, ValidatedEndpoint};
use ureq::unversioned::resolver::Resolver;
use ureq::unversioned::transport::NextTimeout;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct SyncTestServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    handle: thread::JoinHandle<()>,
}

fn spawn_sync_http_server(
    responses: Vec<(&'static str, String, String)>,
) -> Result<SyncTestServer, Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = Arc::clone(&hits);

    let handle = thread::spawn(move || {
        for (status, extra_headers, body) in responses {
            let Ok((mut sock, _)) = listener.accept() else {
                break;
            };
            hits_srv.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 {status}\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes());
        }
    });

    Ok(SyncTestServer { addr, hits, handle })
}

#[test]
fn pinned_ureq_resolver_connects_only_to_prevalidated_socket_addr_blocking_rebinding() -> TestResult
{
    let SyncTestServer {
        addr: trusted_addr,
        hits: trusted_hits,
        handle: trusted_handle,
    } = spawn_sync_http_server(vec![(
        "200 OK",
        "Content-Type: application/octet-stream\r\n".to_string(),
        "pinned-icon-zip-bytes".to_string(),
    )])?;
    let SyncTestServer {
        addr: trap_addr,
        hits: trap_hits,
        handle: _trap_handle,
    } = spawn_sync_http_server(vec![(
        "200 OK",
        String::new(),
        "rebind-trap-hit".to_string(),
    )])?;

    // Verify PinnedUreqResolver rejects mismatched host/port and empty addrs.
    let ep = ValidatedEndpoint {
        url: format!(
            "http://icons.example.test:{}/icons.zip",
            trusted_addr.port()
        ),
        host: "icons.example.test".to_string(),
        port: trusted_addr.port(),
        is_local_loopback: true,
        resolved_addrs: vec![trusted_addr.ip()],
    };
    let resolver = PinnedUreqResolver::new(&ep)?;
    assert_eq!(resolver.expected_host(), "icons.example.test");
    assert_eq!(resolver.expected_port(), trusted_addr.port());
    assert_eq!(resolver.pinned_addrs(), &[trusted_addr]);

    let cfg = ureq::config::Config::default();
    let bad_host_uri: ureq::http::Uri =
        format!("http://evil.example.test:{}/icons.zip", trusted_addr.port()).parse()?;
    assert!(resolver
        .resolve(&bad_host_uri, &cfg, NextTimeout::default())
        .is_err());
    let bad_port_uri: ureq::http::Uri =
        format!("http://icons.example.test:{}/icons.zip", trap_addr.port()).parse()?;
    assert!(resolver
        .resolve(&bad_port_uri, &cfg, NextTimeout::default())
        .is_err());

    let empty_ep = ValidatedEndpoint {
        resolved_addrs: Vec::new(),
        ..ep.clone()
    };
    assert!(PinnedUreqResolver::new(&empty_ep).is_err());

    // Execute pinned fetch: resolve_hop runs once returning `trusted_addr`; any second lookup
    // would return `trap_addr`, and OS DNS cannot resolve `icons.example.test`.
    let resolve_calls = AtomicUsize::new(0);
    let policy = OutboundNetPolicy::for_loopback_test(trusted_addr.port());
    let bytes = fetch_with_policy_and_dns_bounded(
        &policy,
        &ep.url,
        1024 * 1024,
        &NeverCancelled,
        move |_pol, url| {
            let n = resolve_calls.fetch_add(1, Ordering::SeqCst);
            let addr = if n == 0 { trusted_addr } else { trap_addr };
            Ok(ValidatedEndpoint {
                url: url.to_string(),
                host: "icons.example.test".to_string(),
                port: trusted_addr.port(),
                is_local_loopback: true,
                resolved_addrs: vec![addr.ip()],
            })
        },
    )?;

    assert_eq!(bytes, b"pinned-icon-zip-bytes");
    assert_eq!(trusted_hits.load(Ordering::SeqCst), 1);
    assert_eq!(trap_hits.load(Ordering::SeqCst), 0);
    let _ = trusted_handle.join();
    Ok(())
}

#[test]
fn icon_sync_net_blocks_ssrf_urls_and_revalidates_redirects_failing_closed() -> TestResult {
    let SyncTestServer {
        addr: trap_addr,
        hits: trap_hits,
        handle: _trap_handle,
    } = spawn_sync_http_server(vec![("200 OK", String::new(), "trap".to_string())])?;
    let SyncTestServer {
        addr: redir_addr,
        hits: redir_hits,
        handle: redir_handle,
    } = spawn_sync_http_server(vec![(
        "302 Found",
        format!("Location: http://127.0.0.1:{}/steal\r\n", trap_addr.port()),
        String::new(),
    )])?;

    // 1. Default AWS icon sync policy blocks loopback, HTTP, IMDS, RFC1918, IPv4-mapped IPv6, and arbitrary hosts.
    for blocked in [
        format!("http://127.0.0.1:{}/icons.zip", trap_addr.port()),
        "https://127.0.0.1/icons.zip".to_string(),
        "http://aws.amazon.com/architecture/icons/".to_string(),
        "https://169.254.169.254/latest/meta-data/".to_string(),
        "https://10.0.0.1/icons.zip".to_string(),
        "https://[::ffff:169.254.169.254]/icons.zip".to_string(),
        "https://evil.example.com/icons.zip".to_string(),
    ] {
        let err = fetch_https_bounded(&blocked, 1024, &NeverCancelled)
            .err()
            .ok_or_else(|| format!("expected icon_sync SSRF block for {blocked}"))?;
        let msg = err.to_string();
        assert!(
            msg.contains("policy") || msg.contains("SSRF"),
            "unexpected error for {blocked}: {msg}"
        );
    }

    // 2. Manual redirect revalidation: hop 1 (allowlisted redir_port) returns 302 to trap_addr
    //    (non-allowlisted port) -> hop 2 validation fails closed before connecting to trap_addr.
    let redir_policy = OutboundNetPolicy::for_loopback_test(redir_addr.port());
    let redir_url = format!("http://127.0.0.1:{}/start", redir_addr.port());
    let err = fetch_with_policy_and_dns_bounded(
        &redir_policy,
        &redir_url,
        1024 * 1024,
        &NeverCancelled,
        |pol, url| {
            pol.validate_url_with_dns(url).map_err(|e| {
                p2a_infrastructure::InfraError::Port(p2a_ports::PortError::policy_denied(
                    e.to_string(),
                ))
            })
        },
    )
    .err()
    .ok_or("expected redirect to non-allowlisted loopback port to fail closed")?;
    assert!(
        matches!(
            err,
            p2a_infrastructure::InfraError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
        ),
        "expected PolicyDenied error, got: {err:?}"
    );
    assert_eq!(redir_hits.load(Ordering::SeqCst), 1);
    assert_eq!(trap_hits.load(Ordering::SeqCst), 0);

    // 3. Even if redirect targets `aws_icon_sync()` public host but DNS resolves to IMDS, hop 2 blocks it.
    let icon_policy = OutboundNetPolicy::for_aws_icon_sync();
    let imds_ip = IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254));
    let imds_err = icon_policy
        .validate_url_with_dns_resolver(
            "https://d1.awsstatic.com/icons.zip",
            icon_policy.dns_timeout(),
            move |_, port| Ok(vec![SocketAddr::new(imds_ip, port)]),
        )
        .err()
        .ok_or("expected IMDS DNS rebinding block")?;
    assert!(imds_err.message.contains("blocked"));

    let _ = redir_handle.join();
    Ok(())
}

#[tokio::test]
async fn app_container_propagates_deny_all_policy_to_catalog_sync_ai_and_cloud_ports() -> TestResult
{
    use p2a_application::{ApplicationError, ProbeModelRequest, ResolveAiProviderRequest};
    use p2a_infrastructure::{AppContainer, AppContainerConfig};
    use p2a_ports::{AiCompletionRequest, CloudDiscoveryTargetRequest, DiscoveryRequest};

    let deny_all = OutboundNetPolicy::with_allowed_https_hosts(Vec::new(), false);
    let mut cfg = AppContainerConfig::in_memory(std::env::temp_dir());
    cfg.outbound_net_policy_override = Some(deny_all);
    let container = AppContainer::build(cfg)?;
    let services = container.services();

    // 1. OfficialCatalogSyncAdapter via services.catalog.sync_official_icons fails closed with PolicyDenied.
    let sync_err = services
        .catalog
        .sync_official_icons(&NeverCancelled)
        .err()
        .ok_or("expected PolicyDenied from catalog.sync_official_icons under deny-all policy")?;
    assert!(
        matches!(
            sync_err,
            ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
        ),
        "expected PolicyDenied, got: {sync_err:?}"
    );

    // 2. OpenAiAdapter, GeminiAdapter, and BedrockAdapter via AppServices fail closed with PolicyDenied.
    for prov in ["openai", "gemini", "bedrock"] {
        let resolved = services
            .models
            .resolve_provider_for_request(ResolveAiProviderRequest {
                provider: Some(prov.to_string()),
                ..Default::default()
            })?;
        let err = resolved
            .provider
            .complete_structured(
                AiCompletionRequest {
                    request_id: format!("deny-{prov}"),
                    model: None,
                    system_prompt: "sys".to_string(),
                    user_prompt: "usr".to_string(),
                    max_output_tokens: 16,
                    temperature_tenths: 0,
                    expect_json: false,
                    image_attachments: Vec::new(),
                    reasoning_effort: None,
                },
                &NeverCancelled,
            )
            .await
            .err()
            .ok_or_else(|| format!("expected PolicyDenied for {prov}"))?;
        assert_eq!(err.category, PortErrorCategory::PolicyDenied);

        let probe = services
            .models
            .probe_provider(
                ProbeModelRequest {
                    protocol_or_provider: prov.to_string(),
                    ..Default::default()
                },
                &NeverCancelled,
            )
            .await?;
        assert!(!probe.ok);
        assert_eq!(probe.status, "invalid_url");
    }

    // 3. MiniStackDiscoveryAdapter via DefaultCloudDiscoveryFactory fails closed with PolicyDenied.
    let mini_err = services
        .discover_cloud_preview(
            &CloudDiscoveryTargetRequest {
                target: "ministack-live".to_string(),
                region: "us-east-1".to_string(),
                profile: None,
                ministack_endpoint: Some("http://127.0.0.1:4566".to_string()),
            },
            DiscoveryRequest::default(),
            None,
            "doc_deny_mini",
            &NeverCancelled,
        )
        .await
        .err()
        .ok_or("expected PolicyDenied from ministack-live under deny-all policy")?;
    assert!(matches!(
        mini_err,
        ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
    ));

    #[cfg(feature = "aws-live")]
    {
        use p2a_application::PricingEstimateOptions;

        let aws_err = services
            .discover_cloud_preview(
                &CloudDiscoveryTargetRequest {
                    target: "aws-live".to_string(),
                    region: "us-east-1".to_string(),
                    profile: None,
                    ministack_endpoint: None,
                },
                DiscoveryRequest::default(),
                None,
                "doc_deny_aws",
                &NeverCancelled,
            )
            .await
            .err()
            .ok_or("expected PolicyDenied from aws-live under deny-all policy")?;
        assert!(matches!(
            aws_err,
            ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
        ));

        let doc = p2a_schema::parse_yaml(
            r#"schema_version: 1
meta:
  id: "doc_pricing_deny"
  title: "Pricing Deny"
  default_region: "us-east-1"
pages:
  - id: "p1"
    name: "P1"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers: []
      nodes:
        - id: "n1"
          label: "Lambda"
          catalog_ref: { catalog_id: "aws-icons", entry_id: "service:compute:aws-lambda", kind: "service", category: "compute", slug: "aws-lambda", asset: "icons/services/compute/aws-lambda.svg" }
      edges: []
"#,
        )?;
        let price_err = services
            .estimate_online_cost(&doc, &PricingEstimateOptions::default(), &NeverCancelled)
            .await
            .err()
            .ok_or("expected PolicyDenied from estimate_online_cost under deny-all policy")?;
        assert!(matches!(
            price_err,
            ApplicationError::Port(ref pe) if pe.category == PortErrorCategory::PolicyDenied
        ));
    }

    Ok(())
}
