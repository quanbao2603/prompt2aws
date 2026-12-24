//! Connection-bound SSRF DNS pinning, timeout, and IP-validation tests (`F-R17-04`).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::Duration;

use p2a_security::net_policy::DEFAULT_DNS_TIMEOUT_SECS;
use p2a_security::{security_error_codes, OutboundNetPolicy};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn outbound_net_policy_aws_icon_sync_enforces_https_and_allowlist() {
    let policy = OutboundNetPolicy::for_aws_icon_sync();
    assert_eq!(
        policy.dns_timeout(),
        Duration::from_secs(DEFAULT_DNS_TIMEOUT_SECS)
    );

    for ok in [
        "https://aws.amazon.com/architecture/icons/",
        "https://d1.awsstatic.com/arch/icon-package.zip",
        "https://github.com/prompt2aws/icons",
        "https://objects.githubusercontent.com/assets/icons.zip",
        "https://raw.githubusercontent.com/aws/icons/main/package.zip",
    ] {
        assert!(
            policy.validate_url(ok).is_ok(),
            "aws_icon_sync policy should allow '{ok}'"
        );
    }

    for blocked in [
        "http://aws.amazon.com/architecture/icons/",
        "http://127.0.0.1:47831/icons.zip",
        "https://127.0.0.1/icons.zip",
        "https://localhost/icons.zip",
        "http://169.254.169.254/latest/meta-data/",
        "https://169.254.169.254/latest/meta-data/",
        "https://10.0.0.1/icons.zip",
        "https://[::ffff:169.254.169.254]/icons.zip",
        "https://awsstatic.com/icons.zip",
        "https://evilawsstatic.com/icons.zip",
        "https://evil.example.com/icons.zip",
    ] {
        let err = policy.validate_url(blocked);
        assert_eq!(
            err.err().map(|e| e.code),
            Some(security_error_codes::SSRF_BLOCKED),
            "aws_icon_sync policy MUST block '{blocked}'"
        );
    }
}

#[test]
fn validate_url_with_dns_timeout_fails_closed_on_dns_stall() {
    let policy = OutboundNetPolicy::cloud_ai_default().with_dns_timeout(Duration::from_millis(30));
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let g = Arc::clone(&gate);
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let res = policy.validate_url_with_dns_resolver(
            "https://api.openai.com/v1/chat/completions",
            policy.dns_timeout(),
            move |_host, _port| {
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
    let res = rx
        .recv_timeout(Duration::from_millis(250))
        .unwrap_or_else(|e| unreachable!("DNS timeout should abort promptly: {e}"));
    {
        let (lock, cv) = &*gate;
        let mut released = lock.lock().unwrap_or_else(|p| p.into_inner());
        *released = true;
        cv.notify_all();
    }
    let _ = worker.join();
    let err = match res {
        Ok(ep) => {
            assert!(
                ep.resolved_addrs.is_empty(),
                "stalled DNS lookup must fail closed"
            );
            return;
        }
        Err(e) => e,
    };
    assert_eq!(err.code, security_error_codes::SSRF_BLOCKED);
    assert!(
        err.message.contains("timed out") || err.message.contains("TIMEOUT"),
        "expected timeout message, got: {}",
        err.message
    );
}

#[test]
fn validate_url_with_dns_resolver_blocks_rebinding_loopback_imds_rfc1918_and_ipv4_mapped_ipv6(
) -> TestResult {
    let policies = [
        (
            OutboundNetPolicy::cloud_ai_default(),
            "https://api.openai.com/v1/chat/completions",
        ),
        (
            OutboundNetPolicy::for_openai_compatible(),
            "https://gateway.example.com/v1/chat/completions",
        ),
        (
            OutboundNetPolicy::for_aws_icon_sync(),
            "https://d1.awsstatic.com/icons.zip",
        ),
    ];

    let blocked_ips = [
        "127.0.0.1",
        "::1",
        "169.254.169.254",
        "10.0.0.5",
        "172.16.0.1",
        "192.168.1.10",
        "100.64.0.1",
        "fc00::1",
        "fe80::1",
        "::ffff:169.254.169.254",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "64:ff9b::169.254.169.254",
        "64:ff9b:1::1",
    ];

    for (policy, url) in &policies {
        for raw_ip in &blocked_ips {
            let ip: IpAddr = raw_ip.parse()?;
            let err = policy
                .validate_url_with_dns_resolver(url, Duration::from_secs(1), move |_, port| {
                    Ok(vec![SocketAddr::new(ip, port)])
                })
                .err()
                .ok_or_else(|| format!("expected SSRF block for {url} -> {raw_ip}"))?;
            assert_eq!(err.code, security_error_codes::SSRF_BLOCKED);
        }

        // Mixed public + IMDS list MUST still fail closed because every resolved IP is validated.
        let pub_ip: IpAddr = "93.184.216.34".parse()?;
        let imds_ip: IpAddr = "169.254.169.254".parse()?;
        let mixed_err = policy
            .validate_url_with_dns_resolver(url, Duration::from_secs(1), move |_, port| {
                Ok(vec![
                    SocketAddr::new(pub_ip, port),
                    SocketAddr::new(imds_ip, port),
                ])
            })
            .err()
            .ok_or("expected mixed public+IMDS DNS list to fail closed")?;
        assert_eq!(mixed_err.code, security_error_codes::SSRF_BLOCKED);

        // Empty resolution MUST fail closed.
        let empty_err = policy
            .validate_url_with_dns_resolver(url, Duration::from_secs(1), |_, _| Ok(Vec::new()))
            .err()
            .ok_or("expected empty DNS result to fail closed")?;
        assert_eq!(empty_err.code, security_error_codes::SSRF_BLOCKED);
    }

    Ok(())
}

#[test]
fn validate_url_with_dns_resolver_returns_pinned_socket_addrs_for_public_ips() -> TestResult {
    let policy = OutboundNetPolicy::for_aws_icon_sync();
    let ip1: IpAddr = "93.184.216.34".parse()?;
    let ip2: IpAddr = "1.1.1.1".parse()?;
    let ep = policy.validate_url_with_dns_resolver(
        "https://d1.awsstatic.com/icons.zip",
        Duration::from_secs(1),
        move |_, port| {
            Ok(vec![
                SocketAddr::new(ip1, port),
                SocketAddr::new(ip2, port),
                SocketAddr::new(ip1, port),
            ])
        },
    )?;
    assert_eq!(ep.host, "d1.awsstatic.com");
    assert_eq!(ep.port, 443);
    assert!(!ep.is_local_loopback);
    assert_eq!(ep.resolved_addrs, vec![ip1, ip2]);
    assert_eq!(
        ep.socket_addrs(),
        vec![SocketAddr::new(ip1, 443), SocketAddr::new(ip2, 443)]
    );
    Ok(())
}
