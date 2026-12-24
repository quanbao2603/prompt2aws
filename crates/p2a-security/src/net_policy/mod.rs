//! SSRF-hardened outbound URL allowlist & DNS-resolved IP policy (`AGENTS.md` §15, `P0-5`).

mod dns;
mod rules;

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use p2a_security_core::SecurityError;

/// Default local Ollama loopback TCP port.
pub const DEFAULT_OLLAMA_PORT: u16 = 11434;
/// Default local MiniStack / LocalStack loopback TCP port.
pub const DEFAULT_MINISTACK_PORT: u16 = 4566;
/// Default bounded DNS resolution timeout (`5s`, `F-R17-04`).
pub const DEFAULT_DNS_TIMEOUT_SECS: u64 = 5;
/// Default bounded DNS resolution timeout as a [`Duration`].
pub const DEFAULT_DNS_TIMEOUT: Duration = Duration::from_secs(DEFAULT_DNS_TIMEOUT_SECS);

/// Validated outbound endpoint approved by `OutboundNetPolicy`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedEndpoint {
    pub url: String,
    pub host: String,
    pub port: u16,
    pub is_local_loopback: bool,
    pub resolved_addrs: Vec<IpAddr>,
}

impl ValidatedEndpoint {
    /// Returns [`SocketAddr`] targets bound strictly to the validated `resolved_addrs` and `port`.
    pub fn socket_addrs(&self) -> Vec<SocketAddr> {
        self.resolved_addrs
            .iter()
            .map(|ip| SocketAddr::new(*ip, self.port))
            .collect()
    }
}

/// Alias for `ValidatedEndpoint` returned by DNS-aware SSRF validation (`P0-5`).
pub type ValidatedOutboundUrl = ValidatedEndpoint;

/// Alias for `SecurityError` returned by outbound network policy validation (`P0-5`).
pub type NetPolicyError = SecurityError;

/// Outbound URL policy preventing SSRF against metadata IPs, private subnets, DNS rebinding,
/// or unauthorized local loopback ports.
#[derive(Debug, Clone)]
pub struct OutboundNetPolicy {
    pub(super) allowed_https_hosts: Vec<String>,
    pub(super) allow_local_loopback_http: bool,
    pub(super) allowed_loopback_ports: Vec<u16>,
    pub(super) allow_any_public_https_host: bool,
    pub(super) dns_timeout: Duration,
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
            dns_timeout: DEFAULT_DNS_TIMEOUT,
        }
    }

    /// Explicit local-first policy strictly for Ollama on loopback port `11434` ONLY.
    pub fn for_local_ollama() -> Self {
        Self {
            allowed_https_hosts: Vec::new(),
            allow_local_loopback_http: true,
            allowed_loopback_ports: vec![DEFAULT_OLLAMA_PORT],
            allow_any_public_https_host: false,
            dns_timeout: DEFAULT_DNS_TIMEOUT,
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
            dns_timeout: DEFAULT_DNS_TIMEOUT,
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
            dns_timeout: DEFAULT_DNS_TIMEOUT,
        }
    }

    /// Strict official AWS Architecture Icons sync policy: HTTPS only on allowlisted
    /// AWS and GitHub icon distribution hosts, zero loopback/private IPs (`F-R17-04`).
    pub fn for_aws_icon_sync() -> Self {
        Self {
            allowed_https_hosts: vec![
                "aws.amazon.com".to_string(),
                "github.com".to_string(),
                "objects.githubusercontent.com".to_string(),
                "raw.githubusercontent.com".to_string(),
                "*.awsstatic.com".to_string(),
            ],
            allow_local_loopback_http: false,
            allowed_loopback_ports: Vec::new(),
            allow_any_public_https_host: false,
            dns_timeout: DEFAULT_DNS_TIMEOUT,
        }
    }

    /// Strict official AWS Public Bulk Price List policy: HTTPS only on
    /// `pricing.us-east-1.amazonaws.com` with zero loopback/private IPs (Wave P1).
    pub fn for_aws_bulk_pricing() -> Self {
        Self {
            allowed_https_hosts: vec!["pricing.us-east-1.amazonaws.com".to_string()],
            allow_local_loopback_http: false,
            allowed_loopback_ports: Vec::new(),
            allow_any_public_https_host: false,
            dns_timeout: DEFAULT_DNS_TIMEOUT,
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
            dns_timeout: DEFAULT_DNS_TIMEOUT,
        }
    }

    /// Strict official GitHub Releases self-update policy: HTTPS only on official GitHub hosts
    /// (`api.github.com`, `github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`),
    /// zero loopback/private IPs (`v0.2.0`).
    pub fn for_github_release_update() -> Self {
        Self {
            allowed_https_hosts: vec![
                "api.github.com".to_string(),
                "github.com".to_string(),
                "objects.githubusercontent.com".to_string(),
                "release-assets.githubusercontent.com".to_string(),
            ],
            allow_local_loopback_http: false,
            allowed_loopback_ports: Vec::new(),
            allow_any_public_https_host: false,
            dns_timeout: DEFAULT_DNS_TIMEOUT,
        }
    }

    /// Explicit loopback policy scoped strictly to a single ephemeral test server port (`P0-5`).
    pub fn for_loopback_test(port: u16) -> Self {
        Self {
            allowed_https_hosts: Vec::new(),
            allow_local_loopback_http: true,
            allowed_loopback_ports: vec![port],
            allow_any_public_https_host: false,
            dns_timeout: DEFAULT_DNS_TIMEOUT,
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
            dns_timeout: DEFAULT_DNS_TIMEOUT,
        }
    }

    /// Explicitly configures allowlisted loopback TCP ports on this policy.
    pub fn with_allowed_loopback_ports(mut self, ports: Vec<u16>) -> Self {
        self.allow_local_loopback_http = !ports.is_empty();
        self.allowed_loopback_ports = ports;
        self
    }

    /// Overrides the bounded DNS resolution timeout (`default = 5s`, `F-R17-04`).
    pub fn with_dns_timeout(mut self, timeout: Duration) -> Self {
        self.dns_timeout = timeout;
        self
    }

    /// Returns the configured bounded DNS resolution timeout.
    pub fn dns_timeout(&self) -> Duration {
        self.dns_timeout
    }

    /// Returns whether `port` is explicitly allowlisted for local loopback access.
    pub fn is_loopback_port_allowed(&self, port: u16) -> bool {
        self.allow_local_loopback_http && self.allowed_loopback_ports.contains(&port)
    }
}

#[cfg(test)]
mod tests {
    use super::OutboundNetPolicy;

    #[test]
    fn github_release_update_policy_enforces_strict_https_github_hosts() {
        let pol = OutboundNetPolicy::for_github_release_update();
        assert!(pol
            .validate_url("https://api.github.com/repos/quanbao2603/prompt2aws/releases/latest")
            .is_ok());
        assert!(pol
            .validate_url(
                "https://github.com/quanbao2603/prompt2aws/releases/download/v0.1.0/SHA256SUMS.txt"
            )
            .is_ok());
        assert!(pol
            .validate_url("https://objects.githubusercontent.com/asset")
            .is_ok());
        assert!(pol
            .validate_url("https://release-assets.githubusercontent.com/asset")
            .is_ok());

        // HTTP, loopback, IMDS, and arbitrary hosts must be blocked.
        assert!(pol
            .validate_url("http://api.github.com/repos/a/b/releases/latest")
            .is_err());
        assert!(pol.validate_url("http://127.0.0.1:47831/").is_err());
        assert!(pol.validate_url("https://127.0.0.1/").is_err());
        assert!(pol
            .validate_url("https://169.254.169.254/latest/meta-data")
            .is_err());
        assert!(pol
            .validate_url("https://example.com/release.tar.gz")
            .is_err());
    }
}
