//! DNS resolution and resolved IPv4/IPv6 SSRF classification (`P0-5`).

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use p2a_security_core::{security_error_codes, SecurityError};

use super::{NetPolicyError, OutboundNetPolicy, ValidatedOutboundUrl};

const MAX_CONCURRENT_DNS_LOOKUPS: usize = 8;
const DNS_CACHE_TTL: Duration = Duration::from_secs(20);
const MAX_DNS_CACHE_ENTRIES: usize = 128;

struct DnsSlotLimiter {
    active: Mutex<usize>,
    cvar: Condvar,
}

struct DnsSlotGuard {
    limiter: &'static DnsSlotLimiter,
}

impl Drop for DnsSlotGuard {
    fn drop(&mut self) {
        let mut active = self
            .limiter
            .active
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *active = active.saturating_sub(1);
        self.limiter.cvar.notify_one();
    }
}

fn dns_limiter() -> &'static DnsSlotLimiter {
    static LIMITER: OnceLock<DnsSlotLimiter> = OnceLock::new();
    LIMITER.get_or_init(|| DnsSlotLimiter {
        active: Mutex::new(0),
        cvar: Condvar::new(),
    })
}

fn acquire_dns_slot(
    host: &str,
    timeout: Duration,
) -> Result<(DnsSlotGuard, Duration), NetPolicyError> {
    let limiter = dns_limiter();
    let deadline = Instant::now() + timeout;
    let slot_err = || {
        SecurityError::new(
            security_error_codes::SSRF_BLOCKED,
            format!("DNS resolution slot limit ({MAX_CONCURRENT_DNS_LOOKUPS}) timed out for '{host}' (TIMEOUT)"),
        )
    };
    let mut active = limiter.active.lock().unwrap_or_else(|p| p.into_inner());
    while *active >= MAX_CONCURRENT_DNS_LOOKUPS {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err(slot_err());
        }
        let (guard, wait_res) = limiter
            .cvar
            .wait_timeout(active, rem)
            .unwrap_or_else(|p| p.into_inner());
        active = guard;
        if wait_res.timed_out() && *active >= MAX_CONCURRENT_DNS_LOOKUPS {
            return Err(slot_err());
        }
    }
    *active += 1;
    let remaining = deadline.saturating_duration_since(Instant::now());
    Ok((DnsSlotGuard { limiter }, remaining))
}

struct DnsCacheEntry {
    expires_at: Instant,
    addrs: Vec<SocketAddr>,
}

fn dns_cache() -> &'static Mutex<HashMap<(String, u16), DnsCacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<(String, u16), DnsCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn resolve_system_dns_cached(
    host: &str,
    port: u16,
    timeout: Duration,
) -> Result<Vec<SocketAddr>, NetPolicyError> {
    let key = (host.to_ascii_lowercase(), port);
    let now = Instant::now();
    {
        let mut cache = dns_cache().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = cache.get(&key) {
            if now < entry.expires_at {
                return Ok(entry.addrs.clone());
            }
        }
        cache.remove(&key);
    }

    let addrs = resolve_host_with_timeout(host, port, timeout, system_dns_lookup)?;
    if !addrs.is_empty() {
        let mut cache = dns_cache().lock().unwrap_or_else(|p| p.into_inner());
        let now_after = Instant::now();
        if cache.len() >= MAX_DNS_CACHE_ENTRIES {
            cache.retain(|_, v| now_after < v.expires_at);
            if cache.len() >= MAX_DNS_CACHE_ENTRIES {
                if let Some(oldest_key) = cache
                    .iter()
                    .min_by_key(|(_, v)| v.expires_at)
                    .map(|(k, _)| k.clone())
                {
                    cache.remove(&oldest_key);
                }
            }
        }
        cache.insert(
            key,
            DnsCacheEntry {
                expires_at: now_after + DNS_CACHE_TTL,
                addrs: addrs.clone(),
            },
        );
    }
    Ok(addrs)
}

impl OutboundNetPolicy {
    /// Pure SSRF IP classifier verifying a single resolved `IpAddr` and `port` (`P0-5`).
    /// Blocks IMDS/link-local, RFC1918, CGNAT, ULA, unspecified, multicast, broadcast,
    /// documentation/reserved ranges, IPv4-mapped/NAT64, and non-allowlisted loopback.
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
        if v4.is_private()
            || v4.is_link_local()
            || v4.is_unspecified()
            || v4.is_broadcast()
            || v4.is_multicast()
            || v4.is_documentation()
            || oct[0] == 0
            || (oct[0] == 100 && (oct[1] & 0xc0) == 64)
            || (oct[0] == 192 && oct[1] == 0 && oct[2] == 0)
            || (oct[0] == 198 && (oct[1] & 0xfe) == 18)
            || oct[0] >= 240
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
        let mut endpoint = self.validate_url(raw_url)?;
        if let Ok(ip) = endpoint.host.parse::<IpAddr>() {
            self.validate_resolved_ip(ip, endpoint.port)?;
            endpoint.resolved_addrs = vec![ip];
            return Ok(endpoint);
        }
        let resolved_addrs = resolve_system_dns_cached(&endpoint.host, endpoint.port, timeout)?;
        endpoint.resolved_addrs = self.filter_and_validate_resolved_ips(
            &endpoint.host,
            endpoint.port,
            endpoint.is_local_loopback,
            resolved_addrs,
        )?;
        Ok(endpoint)
    }

    /// Resolves `host:port` using the bounded DNS pool & short-TTL cache and returns
    /// SSRF-validated `SocketAddr` targets (`CORE-P1-2`).
    pub fn resolve_validated_addrs(
        &self,
        host: &str,
        port: u16,
    ) -> Result<Vec<SocketAddr>, NetPolicyError> {
        let trimmed = host.trim();
        let norm = trimmed
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(trimmed)
            .to_ascii_lowercase();
        if norm.is_empty() || port == 0 {
            return Err(SecurityError::new(
                security_error_codes::INVALID_URL,
                "DNS lookup requires non-empty host and non-zero port",
            ));
        }
        if let Ok(ip) = norm.parse::<IpAddr>() {
            self.validate_resolved_ip(ip, port)?;
            return Ok(vec![SocketAddr::new(ip, port)]);
        }
        let is_local_loopback = norm == "localhost";
        if is_local_loopback && !self.is_loopback_port_allowed(port) {
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                format!(
                    "localhost target 'localhost:{port}' is blocked unless explicitly allowlisted"
                ),
            ));
        }
        let resolved_addrs = resolve_system_dns_cached(&norm, port, self.dns_timeout)?;
        let ips =
            self.filter_and_validate_resolved_ips(&norm, port, is_local_loopback, resolved_addrs)?;
        Ok(ips
            .into_iter()
            .map(|ip| SocketAddr::new(ip, port))
            .collect())
    }

    /// Deterministic cache key for pooling outbound HTTP clients per policy (`CORE-P1-2`).
    pub fn pool_cache_key(&self) -> (Vec<String>, bool, Vec<u16>, bool, Duration) {
        (
            self.allowed_https_hosts.clone(),
            self.allow_local_loopback_http,
            self.allowed_loopback_ports.clone(),
            self.allow_any_public_https_host,
            self.dns_timeout,
        )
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
        endpoint.resolved_addrs = self.filter_and_validate_resolved_ips(
            &endpoint.host,
            endpoint.port,
            endpoint.is_local_loopback,
            resolved_addrs,
        )?;
        Ok(endpoint)
    }

    fn filter_and_validate_resolved_ips(
        &self,
        host: &str,
        port: u16,
        is_local_loopback: bool,
        resolved_addrs: Vec<SocketAddr>,
    ) -> Result<Vec<IpAddr>, NetPolicyError> {
        let mut addrs: Vec<IpAddr> = Vec::new();
        for sock_addr in resolved_addrs {
            let ip = sock_addr.ip();
            if !is_local_loopback && is_loopback_ip(ip) {
                return Err(SecurityError::new(
                    security_error_codes::SSRF_BLOCKED,
                    format!(
                        "external host '{host}' resolved to loopback address '{ip}' (DNS rebinding blocked)"
                    ),
                ));
            }
            self.validate_resolved_ip(ip, port)?;
            if !addrs.contains(&ip) {
                addrs.push(ip);
            }
        }
        if addrs.is_empty() {
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                format!("DNS resolution returned no addresses for host '{host}'"),
            ));
        }
        Ok(addrs)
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
    let (slot_guard, remaining) = acquire_dns_slot(host, timeout)?;
    let (tx, rx) = mpsc::sync_channel(1);
    let host_owned = host.to_string();
    std::thread::Builder::new()
        .name("p2a-dns-lookup".to_string())
        .spawn(move || {
            let _slot = slot_guard;
            let res = resolver(&host_owned, port);
            let _ = tx.send(res);
        })
        .map_err(|err| {
            SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                format!("failed to spawn DNS verification worker for '{host}': {err}"),
            )
        })?;

    match rx.recv_timeout(remaining) {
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
