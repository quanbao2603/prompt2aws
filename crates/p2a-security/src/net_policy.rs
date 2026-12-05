//! SSRF-hardened outbound URL allowlist & DNS-resolved IP policy (`AGENTS.md` §15, `P0-5`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use p2a_security_core::{security_error_codes, SecurityError};

/// Default local Ollama loopback TCP port.
pub const DEFAULT_OLLAMA_PORT: u16 = 11434;
/// Default local MiniStack / LocalStack loopback TCP port.
pub const DEFAULT_MINISTACK_PORT: u16 = 4566;

/// Validated outbound endpoint approved by `OutboundNetPolicy`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedEndpoint {
    pub url: String,
    pub host: String,
    pub port: u16,
    pub is_local_loopback: bool,
    pub resolved_addrs: Vec<IpAddr>,
}

/// Alias for `ValidatedEndpoint` returned by DNS-aware SSRF validation (`P0-5`).
pub type ValidatedOutboundUrl = ValidatedEndpoint;

/// Alias for `SecurityError` returned by outbound network policy validation (`P0-5`).
pub type NetPolicyError = SecurityError;

/// Outbound URL policy preventing SSRF against metadata IPs, private subnets, DNS rebinding,
/// or unauthorized local loopback ports.
#[derive(Debug, Clone)]
pub struct OutboundNetPolicy {
    allowed_https_hosts: Vec<String>,
    allow_local_loopback_http: bool,
    allowed_loopback_ports: Vec<u16>,
    allow_any_public_https_host: bool,
}

impl OutboundNetPolicy {
    /// Strict cloud AI provider policy: HTTPS only, official provider hosts, zero loopback/private IPs.
    pub fn cloud_ai_default() -> Self {
        Self {
            allowed_https_hosts: vec![
                "api.openai.com".to_string(),
                "generativelanguage.googleapis.com".to_string(),
            ],
            allow_local_loopback_http: false,
            allowed_loopback_ports: Vec::new(),
            allow_any_public_https_host: false,
        }
    }

    /// Explicit local-first policy strictly for Ollama on loopback port `11434` ONLY.
    pub fn for_local_ollama() -> Self {
        Self {
            allowed_https_hosts: Vec::new(),
            allow_local_loopback_http: true,
            allowed_loopback_ports: vec![DEFAULT_OLLAMA_PORT],
            allow_any_public_https_host: false,
        }
    }

    /// Alias for `for_local_ollama()` (port `11434` ONLY).
    pub fn for_ollama() -> Self {
        Self::for_local_ollama()
    }

    /// Explicit local-first policy strictly for MiniStack / LocalStack on loopback port `4566` ONLY.
    pub fn for_local_ministack() -> Self {
        Self {
            allowed_https_hosts: Vec::new(),
            allow_local_loopback_http: true,
            allowed_loopback_ports: vec![DEFAULT_MINISTACK_PORT],
            allow_any_public_https_host: false,
        }
    }

    /// Alias for `for_local_ministack()` (port `4566` ONLY).
    pub fn for_ministack() -> Self {
        Self::for_local_ministack()
    }

    /// Strict AWS Live API policy: HTTPS only on `amazonaws.com` / `*.amazonaws.com`,
    /// with local loopback disabled by default (`P0-5`, `P1-7`).
    pub fn for_aws_live() -> Self {
        Self {
            allowed_https_hosts: vec!["amazonaws.com".to_string(), "*.amazonaws.com".to_string()],
            allow_local_loopback_http: false,
            allowed_loopback_ports: Vec::new(),
            allow_any_public_https_host: false,
        }
    }

    /// AWS Live API policy allowing HTTPS `*.amazonaws.com` PLUS explicitly allowlisted
    /// local loopback ports (e.g., MiniStack `4566` or an ephemeral wire-test server port).
    pub fn for_aws_live_with_loopback_ports(ports: Vec<u16>) -> Self {
        Self::for_aws_live().with_allowed_loopback_ports(ports)
    }

    /// SSRF-hardened policy for user-configured OpenAI/Anthropic-compatible gateways (OpenRouter,
    /// DeepSeek, Groq, Anthropic, custom HTTPS endpoints):
    /// - External hosts MUST use `https://` and have a valid public FQDN (no raw IP literals,
    ///   no RFC1918/link-local/metadata IPs, no `.local`/`.internal` hostnames).
    /// - Loopback (`127.0.0.1`, `[::1]`, `localhost`) is **DISABLED by default** (`P0-5`) to prevent
    ///   SSRF against local services or the local `prompt2aws-server` port (`47831`).
    pub fn for_openai_compatible() -> Self {
        Self {
            allowed_https_hosts: Vec::new(),
            allow_local_loopback_http: false,
            allowed_loopback_ports: Vec::new(),
            allow_any_public_https_host: true,
        }
    }

    /// Explicit loopback policy scoped strictly to a single ephemeral test server port (`P0-5`).
    pub fn for_loopback_test(port: u16) -> Self {
        Self {
            allowed_https_hosts: Vec::new(),
            allow_local_loopback_http: true,
            allowed_loopback_ports: vec![port],
            allow_any_public_https_host: false,
        }
    }

    /// Creates a policy with an explicit HTTPS host allowlist.
    ///
    /// Note: Even if `allow_local_loopback_http` is `true`, callers must explicitly allowlist
    /// target loopback ports via [`Self::with_allowed_loopback_ports`] (fail-closed by default).
    pub fn with_allowed_https_hosts(hosts: Vec<String>, allow_local_loopback_http: bool) -> Self {
        Self {
            allowed_https_hosts: hosts
                .into_iter()
                .map(|h| h.trim().to_ascii_lowercase())
                .filter(|h| !h.is_empty())
                .collect(),
            allow_local_loopback_http,
            allowed_loopback_ports: Vec::new(),
            allow_any_public_https_host: false,
        }
    }

    /// Explicitly configures allowlisted loopback TCP ports on this policy.
    pub fn with_allowed_loopback_ports(mut self, ports: Vec<u16>) -> Self {
        self.allow_local_loopback_http = !ports.is_empty();
        self.allowed_loopback_ports = ports;
        self
    }

    /// Returns whether `port` is explicitly allowlisted for local loopback access.
    pub fn is_loopback_port_allowed(&self, port: u16) -> bool {
        self.allow_local_loopback_http && self.allowed_loopback_ports.contains(&port)
    }

    /// Validates a target URL against scheme, userinfo, IP literal, loopback port, and host allowlist rules.
    pub fn validate_url(&self, raw_url: &str) -> Result<ValidatedEndpoint, SecurityError> {
        let trimmed = raw_url.trim();
        if trimmed.is_empty()
            || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
            || trimmed.contains(' ')
        {
            return Err(SecurityError::new(
                security_error_codes::INVALID_URL,
                "URL contains invalid whitespace or control characters",
            ));
        }

        let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = trimmed.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                "only https:// (or explicit allowlisted loopback http://) URLs are permitted",
            ));
        };

        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if authority.is_empty() {
            return Err(SecurityError::new(
                security_error_codes::INVALID_URL,
                "URL authority/host is empty",
            ));
        }
        if authority.contains('@') {
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                "URLs with embedded userinfo credentials are forbidden",
            ));
        }

        let (host_raw, port) = extract_host_and_port(authority, is_https)?;
        let host = host_raw.to_ascii_lowercase();

        // Check IP literals first to block AWS IMDS (169.254.169.254), RFC1918, unspecified, etc.
        if let Ok(ip) = host.parse::<IpAddr>() {
            if is_loopback_ip(ip) {
                if self.is_loopback_port_allowed(port) {
                    return Ok(ValidatedEndpoint {
                        url: trimmed.to_string(),
                        host,
                        port,
                        is_local_loopback: true,
                        resolved_addrs: vec![ip],
                    });
                }
                return Err(SecurityError::new(
                    security_error_codes::SSRF_BLOCKED,
                    format!(
                        "loopback target '{host}:{port}' is blocked by this outbound SSRF policy"
                    ),
                ));
            }
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                "raw IP literals (private, link-local, metadata, or public) are blocked by SSRF policy",
            ));
        }

        if host == "localhost" {
            if self.is_loopback_port_allowed(port) {
                return Ok(ValidatedEndpoint {
                    url: trimmed.to_string(),
                    host,
                    port,
                    is_local_loopback: true,
                    resolved_addrs: Vec::new(),
                });
            }
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                format!(
                    "localhost target 'localhost:{port}' is blocked unless explicitly allowlisted"
                ),
            ));
        }

        if !is_https {
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                "non-loopback outbound connections must use https://",
            ));
        }

        if self.allow_any_public_https_host {
            validate_public_https_hostname(&host)?;
            return Ok(ValidatedEndpoint {
                url: trimmed.to_string(),
                host,
                port,
                is_local_loopback: false,
                resolved_addrs: Vec::new(),
            });
        }

        let host_allowed = self.allowed_https_hosts.iter().any(|pattern| {
            if let Some(suffix) = pattern.strip_prefix("*.") {
                host.ends_with(&format!(".{suffix}")) && host.len() > suffix.len() + 1
            } else {
                host == *pattern
            }
        });

        if !host_allowed {
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                format!("host '{host}' is not in the outbound HTTPS allowlist"),
            ));
        }

        Ok(ValidatedEndpoint {
            url: trimmed.to_string(),
            host,
            port,
            is_local_loopback: false,
            resolved_addrs: Vec::new(),
        })
    }

    /// Pure SSRF IP classifier verifying a single resolved `IpAddr` and `port` (`P0-5`).
    ///
    /// Rejects AWS IMDS / link-local (`169.254.0.0/16`, `fe80::/10`), RFC1918 (`10.0.0.0/8`,
    /// `172.16.0.0/12`, `192.168.0.0/16`), CGNAT (`100.64.0.0/10`), IPv6 ULA (`fc00::/7`),
    /// unspecified (`0.0.0.0/8`, `::`), multicast, broadcast, documentation/reserved blocks,
    /// IPv4-mapped IPv6 (`::ffff:0:0/96`), NAT64 (`64:ff9b::/96`), and loopback (`127.0.0.0/8`,
    /// `::1`) unless `port` is explicitly allowlisted for loopback on this policy.
    pub fn validate_resolved_ip(&self, ip: IpAddr, port: u16) -> Result<(), NetPolicyError> {
        match ip {
            IpAddr::V4(v4) => self.validate_resolved_ipv4(v4, port),
            IpAddr::V6(v6) => self.validate_resolved_ipv6(v6, port),
        }
    }

    fn validate_resolved_ipv4(&self, v4: Ipv4Addr, port: u16) -> Result<(), NetPolicyError> {
        if v4.is_loopback() {
            if self.is_loopback_port_allowed(port) {
                return Ok(());
            }
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                format!("resolved loopback IP '{v4}:{port}' is blocked by SSRF policy"),
            ));
        }

        let oct = v4.octets();
        let is_this_network = oct[0] == 0; // 0.0.0.0/8
        let is_cgnat = oct[0] == 100 && (oct[1] & 0xc0) == 64; // 100.64.0.0/10
        let is_ietf_protocol = oct[0] == 192 && oct[1] == 0 && oct[2] == 0; // 192.0.0.0/24
        let is_benchmark = oct[0] == 198 && (oct[1] & 0xfe) == 18; // 198.18.0.0/15
        let is_reserved = oct[0] >= 240; // 240.0.0.0/4

        if v4.is_private()
            || v4.is_link_local()
            || v4.is_unspecified()
            || v4.is_broadcast()
            || v4.is_multicast()
            || v4.is_documentation()
            || is_this_network
            || is_cgnat
            || is_ietf_protocol
            || is_benchmark
            || is_reserved
        {
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                format!("resolved non-public IPv4 address '{v4}' is blocked by SSRF policy"),
            ));
        }

        Ok(())
    }

    fn validate_resolved_ipv6(&self, v6: Ipv6Addr, port: u16) -> Result<(), NetPolicyError> {
        // Unwrap IPv4-mapped IPv6 (`::ffff:a.b.c.d`) so mapped private/IMDS/loopback IPs cannot bypass IPv4 rules.
        if let Some(v4) = v6.to_ipv4_mapped() {
            return self.validate_resolved_ipv4(v4, port);
        }

        if v6.is_loopback() {
            if self.is_loopback_port_allowed(port) {
                return Ok(());
            }
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                format!("resolved IPv6 loopback '[{v6}]:{port}' is blocked by SSRF policy"),
            ));
        }

        let seg = v6.segments();
        // Unwrap NAT64 well-known prefix (`64:ff9b::/96`) and inspect embedded IPv4 address.
        if seg[0] == 0x0064
            && seg[1] == 0xff9b
            && seg[2] == 0
            && seg[3] == 0
            && seg[4] == 0
            && seg[5] == 0
        {
            let embedded = Ipv4Addr::new(
                (seg[6] >> 8) as u8,
                (seg[6] & 0xff) as u8,
                (seg[7] >> 8) as u8,
                (seg[7] & 0xff) as u8,
            );
            return self.validate_resolved_ipv4(embedded, port);
        }

        let is_ula = (seg[0] & 0xfe00) == 0xfc00; // fc00::/7
        let is_link_local = (seg[0] & 0xffc0) == 0xfe80; // fe80::/10
        let is_site_local = (seg[0] & 0xffc0) == 0xfec0; // fec0::/10 (deprecated)
        let is_documentation = seg[0] == 0x2001 && seg[1] == 0x0db8; // 2001:db8::/32
        let is_ipv4_compat =
            seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0;

        if v6.is_unspecified()
            || v6.is_multicast()
            || is_ula
            || is_link_local
            || is_site_local
            || is_documentation
            || is_ipv4_compat
        {
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                format!("resolved non-public IPv6 address '{v6}' is blocked by SSRF policy"),
            ));
        }

        Ok(())
    }

    /// Validates URL syntax/policy AND resolves DNS via `std::net::ToSocketAddrs`, checking EVERY
    /// resolved `IpAddr` against [`Self::validate_resolved_ip`] to block DNS-rebinding SSRF (`P0-5`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn validate_url_with_dns(
        &self,
        raw_url: &str,
    ) -> Result<ValidatedOutboundUrl, NetPolicyError> {
        use std::net::ToSocketAddrs;

        let mut endpoint = self.validate_url(raw_url)?;

        if let Ok(ip) = endpoint.host.parse::<IpAddr>() {
            self.validate_resolved_ip(ip, endpoint.port)?;
            endpoint.resolved_addrs = vec![ip];
            return Ok(endpoint);
        }

        let resolved_iter = (endpoint.host.as_str(), endpoint.port)
            .to_socket_addrs()
            .map_err(|err| {
                SecurityError::new(
                    security_error_codes::SSRF_BLOCKED,
                    format!(
                        "DNS resolution failed for outbound host '{}': {err}",
                        endpoint.host
                    ),
                )
            })?;

        let mut addrs: Vec<IpAddr> = Vec::new();
        for sock_addr in resolved_iter {
            let ip = sock_addr.ip();
            if !endpoint.is_local_loopback && is_loopback_ip(ip) {
                return Err(SecurityError::new(
                    security_error_codes::SSRF_BLOCKED,
                    format!(
                        "external host '{}' resolved to loopback address '{ip}' (DNS rebinding blocked)",
                        endpoint.host
                    ),
                ));
            }
            self.validate_resolved_ip(ip, endpoint.port)?;
            if !addrs.contains(&ip) {
                addrs.push(ip);
            }
        }

        if addrs.is_empty() {
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                format!(
                    "DNS resolution returned no addresses for host '{}'",
                    endpoint.host
                ),
            ));
        }

        endpoint.resolved_addrs = addrs;
        Ok(endpoint)
    }
}

fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

fn validate_public_https_hostname(host: &str) -> Result<(), SecurityError> {
    if host.is_empty()
        || !host.contains('.')
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
    {
        return Err(SecurityError::new(
            security_error_codes::SSRF_BLOCKED,
            format!("external host '{host}' must be a valid public FQDN"),
        ));
    }

    for suffix in [
        ".local",
        ".internal",
        ".localhost",
        ".localdomain",
        ".lan",
        ".home.arpa",
        ".corp",
        ".intranet",
        ".nip.io",
        ".sslip.io",
        ".xip.io",
    ] {
        if host.ends_with(suffix) {
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                format!("internal/local host '{host}' is blocked by SSRF policy"),
            ));
        }
    }

    if matches!(
        host,
        "metadata.google.internal" | "metadata.goog" | "instance-data"
    ) {
        return Err(SecurityError::new(
            security_error_codes::SSRF_BLOCKED,
            format!("cloud metadata host '{host}' is blocked by SSRF policy"),
        ));
    }

    let labels: Vec<&str> = host.split('.').collect();
    for label in &labels {
        if label.is_empty()
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(SecurityError::new(
                security_error_codes::INVALID_URL,
                format!("host '{host}' contains invalid DNS characters"),
            ));
        }
    }

    // Reject numeric/octal/hex IP-obfuscated TLDs (e.g. `0177.0.0.1` or `169.254.169.254`).
    let tld = labels.last().copied().unwrap_or_default();
    if tld.len() < 2 || !tld.bytes().all(|b| b.is_ascii_lowercase()) {
        return Err(SecurityError::new(
            security_error_codes::SSRF_BLOCKED,
            format!("host '{host}' must end with an alphabetic public TLD"),
        ));
    }

    Ok(())
}

fn extract_host_and_port(authority: &str, is_https: bool) -> Result<(&str, u16), SecurityError> {
    let default_port = if is_https { 443 } else { 80 };
    if let Some(rest) = authority.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return Err(SecurityError::new(
                security_error_codes::INVALID_URL,
                "malformed IPv6 host literal",
            ));
        };
        let host = &rest[..end];
        let trailing = &rest[end + 1..];
        if trailing.is_empty() {
            Ok((host, default_port))
        } else if let Some(port_str) = trailing.strip_prefix(':') {
            let port = parse_valid_port(port_str)?;
            Ok((host, port))
        } else {
            Err(SecurityError::new(
                security_error_codes::INVALID_URL,
                "unexpected characters after IPv6 host literal",
            ))
        }
    } else if let Some((host, port_str)) = authority.rsplit_once(':') {
        let port = parse_valid_port(port_str)?;
        Ok((host, port))
    } else {
        Ok((authority, default_port))
    }
}

fn parse_valid_port(port_str: &str) -> Result<u16, SecurityError> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SecurityError::new(
            security_error_codes::INVALID_URL,
            "invalid port in URL authority",
        ));
    }
    let port = port_str.parse::<u16>().map_err(|_| {
        SecurityError::new(
            security_error_codes::INVALID_URL,
            "port out of valid TCP range (1..=65535)",
        )
    })?;
    if port == 0 {
        return Err(SecurityError::new(
            security_error_codes::INVALID_URL,
            "TCP port 0 is not permitted",
        ));
    }
    Ok(port)
}
