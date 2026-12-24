//! Isolated CLI-only OS loopback browser launcher (`ADR-021`, `P2-1`, Gate 5 allowlisted).
//!
//! Security invariants:
//! - Strictly validates `http://127.0.0.1:<port>/...` or `http://[::1]:<port>/...` before spawn.
//! - Uses direct arg-array OS launcher (`rundll32.exe` / `open` / `xdg-open`), NEVER a shell.
//! - Rejects control chars, whitespace, backslashes, and redacted secret patterns.

use std::process::{Command, Stdio};

use p2a_application::redact_chat_text;

use crate::cli_types::CliFailure;

/// Validates that `raw_url` is a strict local loopback HTTP URL (`http://127.0.0.1:<port>...`
/// or `http://[::1]:<port>...`) with no control chars, whitespace, or secret patterns.
pub fn validate_loopback_browser_url(raw_url: &str) -> Result<(), CliFailure> {
    if raw_url.is_empty()
        || raw_url.len() > 2048
        || raw_url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(CliFailure::validation(
            "UNSAFE_BROWSER_URL: browser launch URL must not contain whitespace, backslashes, or control characters",
        )
        .with_error_code("UNSAFE_BROWSER_URL"));
    }
    if redact_chat_text(raw_url) != raw_url {
        return Err(CliFailure::validation(
            "UNSAFE_BROWSER_URL: refusing to launch URL containing secret pattern",
        )
        .with_error_code("UNSAFE_BROWSER_URL"));
    }
    let Some(rest) = raw_url.strip_prefix("http://") else {
        return Err(CliFailure::validation(
            "UNSAFE_BROWSER_URL: only http:// loopback URLs are permitted for --browser",
        )
        .with_error_code("UNSAFE_BROWSER_URL"));
    };
    let (authority, tail_ok) = if let Some(after_v4) = rest.strip_prefix("127.0.0.1:") {
        split_port_and_tail(after_v4)
    } else if let Some(after_v6) = rest.strip_prefix("[::1]:") {
        split_port_and_tail(after_v6)
    } else {
        return Err(CliFailure::validation(
            "UNSAFE_BROWSER_URL: browser launch is strictly restricted to 127.0.0.1 or [::1]",
        )
        .with_error_code("UNSAFE_BROWSER_URL"));
    };
    let port: u16 = authority.parse().map_err(|_| {
        CliFailure::validation(
            "UNSAFE_BROWSER_URL: loopback URL must specify numeric port 1..=65535",
        )
        .with_error_code("UNSAFE_BROWSER_URL")
    })?;
    if port == 0 || !tail_ok {
        return Err(CliFailure::validation(
            "UNSAFE_BROWSER_URL: invalid loopback port or path separator in URL",
        )
        .with_error_code("UNSAFE_BROWSER_URL"));
    }
    Ok(())
}

fn split_port_and_tail(after_colon: &str) -> (&str, bool) {
    match after_colon.find(['/', '?', '#']) {
        Some(idx) => {
            let tail = &after_colon[idx..];
            (
                &after_colon[..idx],
                tail.starts_with('/') || tail.starts_with('#') || tail.starts_with('?'),
            )
        }
        None => (after_colon, true),
    }
}

fn launcher_program_and_args(url: &str) -> (&'static str, Vec<&str>) {
    #[cfg(target_os = "windows")]
    {
        ("rundll32.exe", vec!["url.dll,FileProtocolHandler", url])
    }
    #[cfg(target_os = "macos")]
    {
        ("open", vec![url])
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        ("xdg-open", vec![url])
    }
}

/// Validates `url` and spawns the OS browser opener via direct arg array (never shell).
pub fn launch_loopback_browser(url: &str) -> Result<(), CliFailure> {
    validate_loopback_browser_url(url)?;
    let (program, args) = launcher_program_and_args(url);
    Command::new(program)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| {
            CliFailure::runtime(format!(
                "BROWSER_LAUNCH_FAILED: failed invoking '{program}': {err}"
            ))
            .with_error_code("BROWSER_LAUNCH_FAILED")
            .with_hint("Use `prompt2aws open --print-url` and open the URL manually.")
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_strict_loopback_urls_and_rejects_external_or_metachars() {
        assert!(validate_loopback_browser_url("http://127.0.0.1:47831/#doc=demo").is_ok());
        assert!(validate_loopback_browser_url("http://[::1]:8080/").is_ok());
        assert!(validate_loopback_browser_url("https://example.com/#doc=demo").is_err());
        assert!(validate_loopback_browser_url("http://169.254.169.254/latest").is_err());
        assert!(validate_loopback_browser_url("file:///etc/passwd").is_err());
        assert!(validate_loopback_browser_url("http://127.0.0.1:47831/#doc=a b").is_err());
        assert!(validate_loopback_browser_url("http://127.0.0.1:0/#doc=demo").is_err());
        assert!(validate_loopback_browser_url(
            "http://127.0.0.1:47831/#doc=sk-1234567890abcdef1234567890abcdef"
        )
        .is_err());
    }
}
