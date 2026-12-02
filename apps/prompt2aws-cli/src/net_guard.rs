use std::io::Read;
use std::net::IpAddr;
use std::time::Duration;

pub const MAX_HTML_BYTES: u64 = 5 * 1024 * 1024;
pub const MAX_ARCHIVE_BYTES: u64 = 150 * 1024 * 1024;
pub const MAX_REDIRECTS: usize = 5;

const ALLOWED_EXACT_HOSTS: &[&str] = &[
    "aws.amazon.com",
    "github.com",
    "objects.githubusercontent.com",
    "raw.githubusercontent.com",
];

const ALLOWED_SUFFIX_HOSTS: &[&str] = &[".awsstatic.com"];

/// Validates an outbound HTTPS URL against SSRF allowlists, rejecting plain HTTP,
/// embedded credentials, IP literals, localhost, private domains, and unknown hosts.
pub fn validate_sync_url(raw_url: &str) -> Result<String, String> {
    let trimmed = raw_url.trim();
    let Some(without_scheme) = trimmed.strip_prefix("https://") else {
        return Err(format!(
            "SSRF guard rejected non-HTTPS URL: '{trimmed}' (only https:// is permitted)"
        ));
    };

    if without_scheme.is_empty()
        || without_scheme
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(format!("invalid URL syntax: '{trimmed}'"));
    }

    let authority_end = without_scheme
        .find(['/', '?', '#'])
        .unwrap_or(without_scheme.len());
    let authority = &without_scheme[..authority_end];
    if authority.is_empty() {
        return Err(format!("URL missing host authority: '{trimmed}'"));
    }
    if authority.contains('@') {
        return Err(format!(
            "SSRF guard rejected URL with embedded credentials: '{trimmed}'"
        ));
    }

    // Reject bracketed IPv6 literals or parse host before optional `:port`
    if authority.starts_with('[') {
        return Err(format!(
            "SSRF guard rejected IPv6 literal host in URL: '{trimmed}'"
        ));
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    if host.is_empty() {
        return Err(format!("URL missing host: '{trimmed}'"));
    }
    if host.parse::<IpAddr>().is_ok() {
        return Err(format!(
            "SSRF guard rejected raw IP address host '{host}' in URL"
        ));
    }
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(format!(
            "SSRF guard rejected local/internal host '{host}' in URL"
        ));
    }

    let allowed = ALLOWED_EXACT_HOSTS.contains(&host.as_str())
        || ALLOWED_SUFFIX_HOSTS
            .iter()
            .any(|suffix| host.ends_with(suffix) && host.len() > suffix.len());

    if !allowed {
        return Err(format!(
            "SSRF guard blocked host '{host}' (not in allowlist)"
        ));
    }

    Ok(trimmed.to_string())
}

/// Fetches an allowlisted HTTPS resource with strict connect/global timeouts,
/// per-hop redirect SSRF validation (max 5 redirects), and response-size caps.
pub fn fetch_https_bounded(initial_url: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(120)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);

    let mut current_url = validate_sync_url(initial_url)?;

    for hop in 0..=MAX_REDIRECTS {
        let mut response = agent
            .get(&current_url)
            .header("User-Agent", "prompt2aws-cli/0.1")
            .call()
            .map_err(|err| format!("HTTP request failed for '{current_url}': {err}"))?;

        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_REDIRECTS {
                return Err(format!(
                    "redirect limit exceeded ({MAX_REDIRECTS}) while fetching '{initial_url}'"
                ));
            }
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| format!("redirect ({status}) missing Location header"))?;
            let resolved = resolve_redirect_url(&current_url, location)?;
            current_url = validate_sync_url(&resolved)?;
            continue;
        }

        if !(200..300).contains(&status) {
            return Err(format!(
                "HTTP request to '{current_url}' returned status {status}"
            ));
        }

        let mut buf = Vec::new();
        let mut reader = response
            .body_mut()
            .as_reader()
            .take(max_bytes.saturating_add(1));
        reader
            .read_to_end(&mut buf)
            .map_err(|err| format!("failed reading response body from '{current_url}': {err}"))?;

        if buf.len() as u64 > max_bytes {
            return Err(format!(
                "response from '{current_url}' exceeded max size limit ({max_bytes} bytes)"
            ));
        }

        return Ok(buf);
    }

    Err(format!("redirect limit exceeded for '{initial_url}'"))
}

fn resolve_redirect_url(base_url: &str, location: &str) -> Result<String, String> {
    if location.starts_with("https://") || location.starts_with("http://") {
        return Ok(location.to_string());
    }
    if location.starts_with('/') {
        let after_scheme = base_url
            .strip_prefix("https://")
            .ok_or_else(|| format!("invalid base URL '{base_url}'"))?;
        let origin_end = after_scheme
            .find(['/', '?', '#'])
            .unwrap_or(after_scheme.len());
        let origin = &after_scheme[..origin_end];
        return Ok(format!("https://{origin}{location}"));
    }
    Err(format!(
        "unsupported relative redirect location '{location}' from '{base_url}'"
    ))
}

#[cfg(test)]
mod tests {
    use super::{resolve_redirect_url, validate_sync_url};

    #[test]
    fn allows_only_official_https_hosts() {
        assert!(validate_sync_url("https://aws.amazon.com/architecture/icons/").is_ok());
        assert!(
            validate_sync_url("https://d1.awsstatic.com/onedam/Icon-package_07312026.abc.zip")
                .is_ok()
        );
        assert!(validate_sync_url("https://github.com/phergoualch/aws-icons").is_ok());
    }

    #[test]
    fn blocks_ssrf_vectors() {
        for bad in [
            "http://aws.amazon.com/architecture/icons/",
            "https://localhost/icons.zip",
            "https://127.0.0.1/icons.zip",
            "https://169.254.169.254/latest/meta-data/",
            "https://[::1]/icons.zip",
            "https://user:pass@aws.amazon.com/icons.zip",
            "https://aws.amazon.com.evil.com/icons.zip",
            "https://evil.com/awsstatic.com/icons.zip",
            "file:///etc/passwd",
        ] {
            assert!(
                validate_sync_url(bad).is_err(),
                "expected SSRF block for '{bad}'"
            );
        }
    }

    #[test]
    fn resolves_absolute_and_root_relative_redirects() -> Result<(), Box<dyn std::error::Error>> {
        let r1 = resolve_redirect_url(
            "https://aws.amazon.com/architecture/icons/",
            "/architecture/icons/v2/",
        )?;
        assert_eq!(r1, "https://aws.amazon.com/architecture/icons/v2/");
        assert!(validate_sync_url(&r1).is_ok());

        let r2 = resolve_redirect_url(
            "https://aws.amazon.com/architecture/icons/",
            "https://169.254.169.254/metadata",
        )?;
        assert!(validate_sync_url(&r2).is_err());
        Ok(())
    }
}
