//! SSRF-hardened outbound URL allowlist policy (`AGENTS.md` §15).

use std::net::IpAddr;

use crate::secret::{security_error_codes, SecurityError};

/// Validated outbound endpoint approved by `OutboundNetPolicy`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedEndpoint {
    pub url: String,
    pub host: String,
    pub is_local_loopback: bool,
}

/// Outbound URL policy preventing SSRF against metadata IPs, private subnets, or unexpected hosts.
#[derive(Debug, Clone)]
pub struct OutboundNetPolicy {
    allowed_https_hosts: Vec<String>,
    allow_local_loopback_http: bool,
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
        }
    }

    /// Explicit local-first policy strictly for Ollama (`http://127.0.0.1` or `http://localhost`).
    pub fn for_local_ollama() -> Self {
        Self {
            allowed_https_hosts: Vec::new(),
            allow_local_loopback_http: true,
        }
    }

    /// Explicit local-first policy for MiniStack / LocalStack test endpoints on loopback.
    pub fn for_local_ministack() -> Self {
        Self {
            allowed_https_hosts: Vec::new(),
            allow_local_loopback_http: true,
        }
    }

    /// Creates a policy with explicit HTTPS host allowlist (e.g. AWS regional endpoints or custom gateway).
    pub fn with_allowed_https_hosts(hosts: Vec<String>, allow_local_loopback_http: bool) -> Self {
        Self {
            allowed_https_hosts: hosts
                .into_iter()
                .map(|h| h.trim().to_ascii_lowercase())
                .filter(|h| !h.is_empty())
                .collect(),
            allow_local_loopback_http,
        }
    }

    /// Validates a target URL against scheme, userinfo, IP literal, and host allowlist rules.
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
                "only https:// (or explicit loopback http://) URLs are permitted",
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

        let host_raw = extract_host(authority)?;
        let host = host_raw.to_ascii_lowercase();

        // Check IP literals first to block AWS IMDS (169.254.169.254), RFC1918, unspecified, etc.
        if let Ok(ip) = host.parse::<IpAddr>() {
            if ip.is_loopback() {
                if self.allow_local_loopback_http {
                    return Ok(ValidatedEndpoint {
                        url: trimmed.to_string(),
                        host,
                        is_local_loopback: true,
                    });
                }
                return Err(SecurityError::new(
                    security_error_codes::SSRF_BLOCKED,
                    "loopback IP targets are blocked by this outbound policy",
                ));
            }
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                "raw IP literals (private, link-local, metadata, or public) are blocked by SSRF policy",
            ));
        }

        if host == "localhost" {
            if self.allow_local_loopback_http {
                return Ok(ValidatedEndpoint {
                    url: trimmed.to_string(),
                    host,
                    is_local_loopback: true,
                });
            }
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                "localhost targets are blocked unless local loopback is explicitly enabled",
            ));
        }

        if !is_https {
            return Err(SecurityError::new(
                security_error_codes::SSRF_BLOCKED,
                "non-loopback outbound connections must use https://",
            ));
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
            is_local_loopback: false,
        })
    }
}

fn extract_host(authority: &str) -> Result<&str, SecurityError> {
    if let Some(rest) = authority.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return Err(SecurityError::new(
                security_error_codes::INVALID_URL,
                "malformed IPv6 host literal",
            ));
        };
        Ok(&rest[..end])
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(SecurityError::new(
                security_error_codes::INVALID_URL,
                "invalid port in URL authority",
            ));
        }
        Ok(host)
    } else {
        Ok(authority)
    }
}
