//! DNS resolution and resolved IPv4/IPv6 SSRF classification (`P0-5`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use p2a_security_core::{security_error_codes, SecurityError};

use super::{NetPolicyError, OutboundNetPolicy, ValidatedOutboundUrl};

impl OutboundNetPolicy {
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
        let is_nat64_local = seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2] == 0x0001; // 64:ff9b:1::/48
        let is_link_local = (seg[0] & 0xffc0) == 0xfe80; // fe80::/10
        let is_site_local = (seg[0] & 0xffc0) == 0xfec0; // fec0::/10 (deprecated)
        let is_documentation = seg[0] == 0x2001 && seg[1] == 0x0db8; // 2001:db8::/32
        let is_ipv4_compat =
            seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0;

        if v6.is_unspecified()
            || v6.is_multicast()
            || is_ula
            || is_nat64_local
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

    /// Validates URL syntax/policy AND resolves DNS with this policy's bounded timeout
    /// (`default = 5s`), checking EVERY resolved `IpAddr` against [`Self::validate_resolved_ip`]
    /// and returning pinned `resolved_addrs` (`P0-5`, `F-R17-04`).
    pub fn validate_url_with_dns(
        &self,
        raw_url: &str,
    ) -> Result<ValidatedOutboundUrl, NetPolicyError> {
        self.validate_url_with_dns_timeout(raw_url, self.dns_timeout)
    }

    /// Validates URL syntax/policy AND resolves DNS within an explicit bounded `timeout`,
    /// failing closed with [`security_error_codes::SSRF_BLOCKED`] on DNS stall (`F-R17-04`).
    pub fn validate_url_with_dns_timeout(
        &self,
        raw_url: &str,
        timeout: Duration,
    ) -> Result<ValidatedOutboundUrl, NetPolicyError> {
        self.validate_url_with_dns_resolver(raw_url, timeout, system_dns_lookup)
    }

    /// Validates URL syntax/policy AND resolves DNS using a caller-supplied lookup function
    /// under a bounded `timeout`, verifying EVERY returned address (`F-R17-04`).
    pub fn validate_url_with_dns_resolver<F>(
        &self,
        raw_url: &str,
        timeout: Duration,
        resolver: F,
    ) -> Result<ValidatedOutboundUrl, NetPolicyError>
    where
        F: FnOnce(&str, u16) -> std::io::Result<Vec<SocketAddr>> + Send + 'static,
    {
        let mut endpoint = self.validate_url(raw_url)?;

        if let Ok(ip) = endpoint.host.parse::<IpAddr>() {
            self.validate_resolved_ip(ip, endpoint.port)?;
            endpoint.resolved_addrs = vec![ip];
            return Ok(endpoint);
        }

        let resolved_addrs =
            resolve_host_with_timeout(&endpoint.host, endpoint.port, timeout, resolver)?;

        let mut addrs: Vec<IpAddr> = Vec::new();
        for sock_addr in resolved_addrs {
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

fn system_dns_lookup(host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
    (host, port).to_socket_addrs().map(Iterator::collect)
}

fn resolve_host_with_timeout<F>(
    host: &str,
    port: u16,
    timeout: Duration,
    resolver: F,
) -> Result<Vec<SocketAddr>, NetPolicyError>
where
    F: FnOnce(&str, u16) -> std::io::Result<Vec<SocketAddr>> + Send + 'static,
{
    let (tx, rx) = mpsc::sync_channel(1);
    let host_owned = host.to_string();
    std::thread::Builder::new()
        .name("p2a-dns-lookup".to_string())
        .spawn(move || {
            let res = resolver(&host_owned, port);
            let _ = tx.send(res);
        })
        .map_err(|err| {
            SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                format!("failed to spawn DNS verification worker for '{host}': {err}"),
            )
        })?;

    match rx.recv_timeout(timeout) {
        Ok(Ok(addrs)) => Ok(addrs),
        Ok(Err(err)) => Err(SecurityError::new(
            security_error_codes::SSRF_BLOCKED,
            format!("DNS resolution failed for outbound host '{host}': {err}"),
        )),
        Err(RecvTimeoutError::Timeout) => Err(SecurityError::new(
            security_error_codes::SSRF_BLOCKED,
            format!(
                "DNS resolution timed out after {}ms for outbound host '{host}' (TIMEOUT)",
                timeout.as_millis()
            ),
        )),
        Err(RecvTimeoutError::Disconnected) => Err(SecurityError::new(
            security_error_codes::SSRF_BLOCKED,
            format!("DNS resolution worker terminated unexpectedly for outbound host '{host}'"),
        )),
    }
}

pub(super) fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}
