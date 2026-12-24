//! GitHub Releases metadata parsing, strict SemVer comparison, target/archive mapping,
//! and SHA-256 verification helpers (`v0.2.0`).

use p2a_ports::{
    port_error_codes, CancellationCheck, PortError, PortErrorCategory, ReleaseApplyResult,
    ReleaseCheckResult,
};
use p2a_security::OutboundNetPolicy;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::shared::ureq_transport::fetch_with_policy_bounded;

pub const MAX_RELEASE_JSON_BYTES: u64 = 1024 * 1024;
pub const MAX_SHA256SUMS_BYTES: u64 = 256 * 1024;
pub const MAX_RELEASE_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_RELEASE_NOTES_CHARS: usize = 8 * 1024;
pub const DEFAULT_API_BASE_URL: &str = "https://api.github.com";

/// Parsed SemVer triple with optional pre-release tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSemver {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Option<String>,
}

/// Strictly validates `owner/repo` slug (ASCII alphanumeric, `.`, `_`, `-`, single slash).
pub fn validate_release_repo(repo: &str) -> Result<String, PortError> {
    let trimmed = repo.trim();
    let mut parts = trimmed.split('/');
    let Some(owner) = parts.next() else {
        return Err(invalid_input("repository must be in owner/repo format"));
    };
    let Some(name) = parts.next() else {
        return Err(invalid_input("repository must be in owner/repo format"));
    };
    if parts.next().is_some()
        || owner.is_empty()
        || name.is_empty()
        || owner.len() > 64
        || name.len() > 100
        || owner == "."
        || owner == ".."
        || name == "."
        || name == ".."
    {
        return Err(invalid_input(
            "repository slug contains invalid segments; expected owner/repo",
        ));
    }
    let valid_seg = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    if !valid_seg(owner) || !valid_seg(name) {
        return Err(invalid_input(
            "repository slug contains disallowed characters; expected owner/repo",
        ));
    }
    Ok(format!("{owner}/{name}"))
}

/// Parses strict SemVer `[v]MAJOR.MINOR.PATCH[-prerelease][+build]`.
pub fn parse_semver(raw: &str) -> Option<ParsedSemver> {
    let s = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    if s.is_empty() || s.len() > 64 {
        return None;
    }
    let without_build = s.split('+').next().unwrap_or(s);
    let (core, prerelease) = match without_build.split_once('-') {
        Some((c, pre)) if !pre.is_empty() => (c, Some(pre.to_string())),
        Some(_) => return None,
        None => (without_build, None),
    };
    let mut nums = core.split('.');
    let major = parse_u64_component(nums.next()?)?;
    let minor = parse_u64_component(nums.next()?)?;
    let patch = parse_u64_component(nums.next()?)?;
    if nums.next().is_some() {
        return None;
    }
    Some(ParsedSemver {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn parse_u64_component(raw: &str) -> Option<u64> {
    if raw.is_empty() || raw.len() > 12 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u64>().ok()
}

/// Returns `true` iff `latest` is strictly newer than `current` by SemVer (prerelease < stable).
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let Some(cur) = parse_semver(current) else {
        return false;
    };
    let Some(lat) = parse_semver(latest) else {
        return false;
    };
    let core_ord = (lat.major, lat.minor, lat.patch).cmp(&(cur.major, cur.minor, cur.patch));
    if core_ord != std::cmp::Ordering::Equal {
        return core_ord == std::cmp::Ordering::Greater;
    }
    match (&cur.prerelease, &lat.prerelease) {
        (None, None) => false,
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (Some(a), Some(b)) => b > a,
    }
}

/// Returns `(target_triple, archive_ext, binary_ext)` for the current compile-time OS/arch.
pub fn current_release_target() -> (&'static str, &'static str, &'static str) {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        ("x86_64-pc-windows-msvc", "zip", ".exe")
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        ("aarch64-pc-windows-msvc", "zip", ".exe")
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        ("x86_64-unknown-linux-gnu", "tar.gz", "")
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        ("aarch64-unknown-linux-gnu", "tar.gz", "")
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        ("aarch64-apple-darwin", "tar.gz", "")
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        ("x86_64-apple-darwin", "tar.gz", "")
    }
    #[cfg(not(any(
        all(
            target_os = "windows",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(
            target_os = "macos",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    )))]
    {
        ("unsupported", "tar.gz", "")
    }
}

#[derive(Debug, Deserialize)]
pub struct GithubAssetJson {
    pub name: String,
    pub browser_download_url: String,
}

#[derive(Debug, Deserialize)]
pub struct GithubReleaseJson {
    pub tag_name: String,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<GithubAssetJson>,
}

/// Parses GitHub release JSON and safely truncates body notes on char boundaries.
pub fn parse_github_release_json(raw: &[u8]) -> Result<GithubReleaseJson, PortError> {
    let mut rel: GithubReleaseJson = serde_json::from_slice(raw).map_err(|err| {
        PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("invalid GitHub release JSON: {err}"),
            false,
        )
    })?;
    if let Some(body) = rel.body.as_mut() {
        if body.len() > MAX_RELEASE_NOTES_CHARS {
            let mut end = MAX_RELEASE_NOTES_CHARS;
            while end > 0 && !body.is_char_boundary(end) {
                end -= 1;
            }
            body.truncate(end);
            body.push_str("\n...");
        }
    }
    Ok(rel)
}

/// Extracts expected SHA-256 hex digest for `asset_name` from `SHA256SUMS.txt`.
pub fn parse_sha256sums_for_asset(sums_text: &str, asset_name: &str) -> Result<String, PortError> {
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash_raw) = parts.next() else {
            continue;
        };
        let Some(file_raw) = parts.next() else {
            continue;
        };
        let file = file_raw.trim_start_matches('*');
        if file == asset_name {
            return normalize_sha256_hex(hash_raw);
        }
    }
    Err(PortError::new(
        port_error_codes::NOT_FOUND,
        PortErrorCategory::NotFound,
        format!("SHA256SUMS.txt does not contain entry for '{asset_name}'"),
        false,
    ))
}

/// Validates a 64-char lowercase hex SHA-256 digest.
pub fn normalize_sha256_hex(raw: &str) -> Result<String, PortError> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.len() != 64 || !lower.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            "invalid SHA-256 hex digest format",
            false,
        ));
    }
    Ok(lower)
}

/// Computes SHA-256 of `bytes` and verifies equality with `expected_hex`.
pub fn verify_sha256_bytes(bytes: &[u8], expected_hex: &str) -> Result<String, PortError> {
    let expected = normalize_sha256_hex(expected_hex)?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual = hex::encode(hasher.finalize());
    if actual != expected {
        return Err(PortError::new(
            port_error_codes::INVALID_RESPONSE,
            PortErrorCategory::InvalidResponse,
            format!("SHA-256 mismatch: expected {expected}, got {actual}"),
            false,
        ));
    }
    Ok(actual)
}

/// Fetches a URL bounded by `max_bytes` using `policy_override` or strict GitHub release policy.
pub fn fetch_release_url(
    url: &str,
    max_bytes: u64,
    policy_override: Option<&OutboundNetPolicy>,
    cancel: &dyn CancellationCheck,
) -> Result<Vec<u8>, PortError> {
    let strict_policy = OutboundNetPolicy::for_github_release_update();
    let policy = policy_override.unwrap_or(&strict_policy);
    fetch_with_policy_bounded(policy, url, max_bytes, cancel)
}

/// Returns `true` when `P2A_DISABLE_UPDATE_CHECK` disables network update checks.
pub fn is_update_check_disabled_by_env() -> bool {
    std::env::var("P2A_DISABLE_UPDATE_CHECK")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

/// Builds the canonical initial `ReleaseCheckResult` when check is skipped/disabled/offline.
pub fn base_check_result(
    current_version: &str,
    repo: &str,
    install_dir: Option<String>,
    rollback_available: bool,
    status_message: impl Into<String>,
) -> ReleaseCheckResult {
    let (target, _, _) = current_release_target();
    let can_self_update = install_dir.is_some();
    ReleaseCheckResult {
        current_version: current_version.to_string(),
        latest_version: None,
        update_available: false,
        disabled: false,
        offline: false,
        can_self_update,
        rollback_available,
        repo: repo.to_string(),
        target: target.to_string(),
        install_dir,
        release_url: None,
        release_notes: None,
        published_at: None,
        checked_at_epoch_secs: 0,
        status_message: status_message.into(),
    }
}

/// Placeholder type marker ensuring `ReleaseApplyResult` stays referenced in shared helpers if needed.
pub fn build_apply_result(
    previous_version: &str,
    installed_version: &str,
    target: &str,
    install_dir: &str,
    sha256: &str,
    updated_binaries: Vec<String>,
    rollback_available: bool,
) -> ReleaseApplyResult {
    ReleaseApplyResult {
        previous_version: previous_version.to_string(),
        installed_version: installed_version.to_string(),
        target: target.to_string(),
        install_dir: install_dir.to_string(),
        sha256: sha256.to_string(),
        updated_binaries,
        rollback_available,
        restart_recommended: true,
    }
}

fn invalid_input(msg: impl Into<String>) -> PortError {
    PortError::new(
        port_error_codes::INVALID_INPUT,
        PortErrorCategory::InvalidInput,
        msg,
        false,
    )
}
