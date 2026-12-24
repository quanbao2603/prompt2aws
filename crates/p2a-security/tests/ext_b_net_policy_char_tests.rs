//! Characterization tests for `p2a_security::net_policy` (`EXT-B` split invariant).

use std::net::IpAddr;

use p2a_security::net_policy::{
    NetPolicyError, OutboundNetPolicy, ValidatedEndpoint, ValidatedOutboundUrl,
    DEFAULT_MINISTACK_PORT, DEFAULT_OLLAMA_PORT,
};
use p2a_security::security_error_codes;

#[test]
fn net_policy_reexports_and_default_ports_preserved() {
    assert_eq!(DEFAULT_OLLAMA_PORT, 11434);
    assert_eq!(DEFAULT_MINISTACK_PORT, 4566);

    let policy = OutboundNetPolicy::with_allowed_https_hosts(
        vec!["  API.OpenAI.com ".to_string(), "".to_string()],
        true,
    );
    // Fail-closed: allow_local_loopback_http=true without allowlisted ports still rejects loopback.
    assert!(!policy.is_loopback_port_allowed(DEFAULT_OLLAMA_PORT));
    assert!(policy
        .validate_url("http://127.0.0.1:11434/api/tags")
        .is_err());

    let res: Result<ValidatedOutboundUrl, NetPolicyError> =
        policy.validate_url("https://api.openai.com/v1/models");
    let ep: ValidatedEndpoint = res.ok().unwrap_or_else(|| unreachable!());
    assert_eq!(ep.host, "api.openai.com");
    assert_eq!(ep.port, 443);
    assert!(!ep.is_local_loopback);
}

#[test]
fn net_policy_url_authority_ports_and_wildcards_characterization() {
    let aws = OutboundNetPolicy::for_aws_live();
    assert!(aws.validate_url("https://amazonaws.com/").is_ok());
    assert!(aws
        .validate_url("https://bedrock-runtime.us-west-2.amazonaws.com/model/m/converse")
        .is_ok());
    assert_eq!(
        aws.validate_url("https://evilamazonaws.com/")
            .err()
            .map(|e| e.code),
        Some(security_error_codes::SSRF_BLOCKED)
    );

    // Invalid URLs (whitespace, embedded control chars, empty authority, bad ports, malformed IPv6)
    for bad in [
        "",
        "   ",
        "https://api.openai.com/bad path",
        "https://api.openai.com/\npath",
        "https:///missing-host",
        "https://api.openai.com:0/v1",
        "https://api.openai.com:65536/v1",
        "https://api.openai.com:abc/v1",
        "https://[::1/v1",
        "https://[::1]extra/v1",
    ] {
        let err = aws
            .validate_url(bad)
            .err()
            .unwrap_or_else(|| unreachable!("expected error for '{bad}'"));
        assert_eq!(err.code, security_error_codes::INVALID_URL, "for '{bad}'");
    }

    // Trailing newline is trimmed before host allowlist check -> SSRF_BLOCKED for non-AWS host
    assert_eq!(
        aws.validate_url("https://api.openai.com/\n")
            .err()
            .map(|e| e.code),
        Some(security_error_codes::SSRF_BLOCKED)
    );

    // Valid IPv6 loopback with explicit port on loopback policy
    let lp = OutboundNetPolicy::for_loopback_test(19443);
    let v6_ep = lp
        .validate_url("http://[::1]:19443/v1")
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(v6_ep.host, "::1");
    assert_eq!(v6_ep.port, 19443);
    assert!(v6_ep.is_local_loopback);
}

#[test]
fn net_policy_public_fqdn_and_dns_ssrf_blocks_obfuscation_and_special_ranges() {
    let compat = OutboundNetPolicy::for_openai_compatible();

    for blocked in [
        "https://singlelabel/v1",
        "https://.leading.dot/v1",
        "https://trailing.dot./v1",
        "https://double..dot.com/v1",
        "https://my.nip.io/v1",
        "https://my.sslip.io/v1",
        "https://my.xip.io/v1",
        "https://router.home.arpa/v1",
        "https://host.corp/v1",
        "https://host.intranet/v1",
        "https://metadata.goog/v1",
        "https://0177.0.0.1/v1",
        "https://169.254.169.254/v1",
        "https://a.1/v1",
    ] {
        assert_eq!(
            compat.validate_url(blocked).err().map(|e| e.code),
            Some(security_error_codes::SSRF_BLOCKED),
            "must block '{blocked}'"
        );
    }

    for invalid_dns in ["https://-bad.example.com/v1", "https://bad-.example.com/v1"] {
        assert_eq!(
            compat.validate_url(invalid_dns).err().map(|e| e.code),
            Some(security_error_codes::INVALID_URL),
            "must reject invalid DNS label '{invalid_dns}'"
        );
    }

    // Special IPv4/IPv6 ranges in validate_resolved_ip
    for special_blocked in [
        "100.64.0.1",
        "192.0.0.1",
        "198.18.0.1",
        "240.0.0.1",
        "fec0::1",
        "2001:db8::1",
        "::10.0.0.1",
        "64:ff9b::10.0.0.1",
        "::ffff:127.0.0.1",
    ] {
        let ip: IpAddr = special_blocked
            .parse()
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(
            compat.validate_resolved_ip(ip, 443).err().map(|e| e.code),
            Some(security_error_codes::SSRF_BLOCKED),
            "must block resolved IP '{special_blocked}'"
        );
    }

    // NAT64 wrapping a public IPv4 address (e.g. 64:ff9b::1.1.1.1) passes IP classifier
    let nat64_pub: IpAddr = "64:ff9b::1.1.1.1"
        .parse()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(compat.validate_resolved_ip(nat64_pub, 443).is_ok());

    // Loopback DNS resolution succeeds only when loopback port is allowlisted
    let lp = OutboundNetPolicy::for_loopback_test(19555);
    let ep = lp
        .validate_url_with_dns("http://[::1]:19555/health")
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        ep.resolved_addrs,
        vec!["::1"
            .parse::<IpAddr>()
            .ok()
            .unwrap_or_else(|| unreachable!())]
    );
    assert_eq!(
        lp.validate_url_with_dns("http://127.0.0.1:47831/health")
            .err()
            .map(|e| e.code),
        Some(security_error_codes::SSRF_BLOCKED)
    );
}
