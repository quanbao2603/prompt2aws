//! Acceptance tests for `CORE-P1-2` DNS concurrency limiter, TTL cache, and SSRF validation.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Barrier, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use p2a_security::{security_error_codes, OutboundNetPolicy};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn resolve_validated_addrs_blocks_ssrf_and_allows_allowlisted_loopback() -> TestResult {
    let cloud = OutboundNetPolicy::cloud_ai_default();
    for bad in [
        "127.0.0.1",
        "localhost",
        "169.254.169.254",
        "10.0.0.1",
        "192.168.1.1",
        "::ffff:169.254.169.254",
    ] {
        let err = cloud
            .resolve_validated_addrs(bad, 443)
            .err()
            .ok_or_else(|| format!("expected SSRF block for '{bad}'"))?;
        assert_eq!(err.code, security_error_codes::SSRF_BLOCKED);
    }

    let loopback = OutboundNetPolicy::for_loopback_test(18080);
    let addrs = loopback.resolve_validated_addrs("127.0.0.1", 18080)?;
    assert_eq!(
        addrs,
        vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 18080)]
    );

    // Unallowlisted port on loopback MUST still fail closed.
    let err = loopback
        .resolve_validated_addrs("127.0.0.1", 47831)
        .err()
        .ok_or("expected unallowlisted loopback port to fail")?;
    assert_eq!(err.code, security_error_codes::SSRF_BLOCKED);
    Ok(())
}

#[test]
fn dns_concurrency_slot_limit_8_bounds_stalled_workers_without_leaking() -> TestResult {
    // Spawn 8 slow DNS workers that hold slots for 150ms, then verify the 9th with 30ms timeout
    // fails closed on the 8-slot limiter rather than spawning an unbounded 9th OS thread.
    let barrier = Arc::new(Barrier::new(9));
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let b = Arc::clone(&barrier);
        let g = Arc::clone(&gate);
        handles.push(thread::spawn(move || {
            let pol =
                OutboundNetPolicy::cloud_ai_default().with_dns_timeout(Duration::from_secs(2));
            let b_inner = Arc::clone(&b);
            let g_inner = Arc::clone(&g);
            let _ = pol.validate_url_with_dns_resolver(
                "https://api.openai.com/v1/models",
                Duration::from_secs(2),
                move |_, port| {
                    b_inner.wait();
                    let (lock, cv) = &*g_inner;
                    let mut released = lock.lock().unwrap_or_else(|p| p.into_inner());
                    while !*released {
                        released = cv.wait(released).unwrap_or_else(|p| p.into_inner());
                    }
                    Ok(vec![SocketAddr::new(
                        IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
                        port,
                    )])
                },
            );
        }));
    }

    barrier.wait();
    let ninth = OutboundNetPolicy::cloud_ai_default()
        .with_dns_timeout(Duration::from_millis(30))
        .validate_url_with_dns_resolver(
            "https://api.openai.com/v1/models",
            Duration::from_millis(30),
            |_, port| {
                Ok(vec![SocketAddr::new(
                    IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
                    port,
                )])
            },
        );
    let err = ninth
        .err()
        .ok_or("expected 9th DNS worker to hit 8-slot limit")?;
    assert_eq!(err.code, security_error_codes::SSRF_BLOCKED);

    {
        let (lock, cv) = &*gate;
        let mut released = lock.lock().unwrap_or_else(|p| p.into_inner());
        *released = true;
        cv.notify_all();
    }
    for h in handles {
        h.join().map_err(|_| "worker panicked")?;
    }

    // After slots release, subsequent lookups succeed immediately.
    let after = OutboundNetPolicy::cloud_ai_default().validate_url_with_dns_resolver(
        "https://api.openai.com/v1/models",
        Duration::from_secs(1),
        |_, port| {
            Ok(vec![SocketAddr::new(
                IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
                port,
            )])
        },
    )?;
    assert_eq!(after.resolved_addrs.len(), 1);
    Ok(())
}
