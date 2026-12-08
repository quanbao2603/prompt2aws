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
