//! URL scheme, authority, port, and public-hostname SSRF validation rules.

use std::net::IpAddr;

use p2a_security_core::{security_error_codes, SecurityError};

use super::{OutboundNetPolicy, ValidatedEndpoint};

impl OutboundNetPolicy {
    /// Validates a loopback-only `http://` endpoint URL and returns its normalized [`ValidatedEndpoint`].
    ///
    /// Rejects empty/control characters, non-HTTP schemes, userinfo credentials, malformed
    /// IPv6/ports, non-loopback hosts (e.g. `169.254.169.254`), and port 0.
    pub fn validate_loopback_http_url(raw_url: &str) -> Result<ValidatedEndpoint, SecurityError> {
        let trimmed = raw_url.trim();
        if trimmed.is_empty()
            || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
            || trimmed.contains(' ')
        {
            return Err(SecurityError::new(
                security_error_codes::INVALID_URL,
                "invalid loopback_http endpoint URL",
            ));
        }
        let Some(rest) = trimmed.strip_prefix("http://") else {
            return Err(if trimmed.contains("://") {
                SecurityError::new(
                    security_error_codes::SSRF_BLOCKED,
                    "loopback_http endpoint must use loopback http://",
                )
            } else {
                SecurityError::new(
                    security_error_codes::INVALID_URL,
                    "loopback_http endpoint must start with http://",
                )
            });
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if authority.is_empty() {
            return Err(SecurityError::new(
                security_error_codes::INVALID_URL,
                "loopback_http endpoint missing host",
            ));
        }
        if authority.contains('@') {
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                "userinfo credentials are forbidden in loopback_http endpoint URL",
            ));
        }
        let (_, port) = extract_host_and_port(authority, false)?;
        Self::for_loopback_test(port).validate_url(trimmed)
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

pub(super) fn parse_valid_port(port_str: &str) -> Result<u16, SecurityError> {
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

pub(super) fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}
