//! Official GitHub Releases self-update adapter (`ReleaseUpdatePort`, `v0.2.0`).
//!
//! - Enforces DNS-pinned SSRF `OutboundNetPolicy::for_github_release_update()` (HTTPS-only GitHub hosts).
//! - Caches `/releases/latest` metadata for 6 hours using injected `ClockPort`.
//! - Honors `P2A_DISABLE_UPDATE_CHECK` (`1`/`true`/`yes`) for zero-network opt-out.
//! - Never fails offline `check_latest` startup; verifies `SHA256SUMS.txt` before atomic binary swap.

pub mod archive;
pub mod github;
pub mod reexec;
pub mod swap;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use p2a_ports::{
    port_error_codes, CancellationCheck, ClockPort, PortError, PortErrorCategory,
    ReleaseApplyRequest, ReleaseApplyResult, ReleaseCheckRequest, ReleaseCheckResult,
    ReleaseRollbackResult, ReleaseUpdatePort, OFFICIAL_RELEASE_REPO,
};
use p2a_security::OutboundNetPolicy;

use archive::extract_release_binaries;
use github::{
    base_check_result, build_apply_result, current_release_target, fetch_release_url,
    is_newer_version, is_update_check_disabled_by_env, parse_github_release_json,
    parse_sha256sums_for_asset, validate_release_repo, verify_sha256_bytes, DEFAULT_API_BASE_URL,
    MAX_RELEASE_ARCHIVE_BYTES, MAX_RELEASE_JSON_BYTES, MAX_SHA256SUMS_BYTES,
};
use swap::{
    detect_can_self_update, has_rollback_backup, rollback_swapped_binaries, stage_and_swap_binaries,
};

pub use reexec::spawn_replacement_executable;
pub use swap::cleanup_stale_staging_dirs;

const CHECK_CACHE_TTL_SECS: u64 = 6 * 60 * 60;

struct CachedReleaseCheck {
    repo: String,
    result: ReleaseCheckResult,
}

/// Outbound adapter implementing [`ReleaseUpdatePort`] via DNS-pinned HTTPS `ureq` transport.
pub struct GithubReleaseUpdateAdapter {
    current_version: String,
    install_dir: Option<PathBuf>,
    api_base_url: String,
    clock: Arc<dyn ClockPort>,
    policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
    cache: Mutex<Option<CachedReleaseCheck>>,
    force_disabled: bool,
}

impl std::fmt::Debug for GithubReleaseUpdateAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GithubReleaseUpdateAdapter")
            .field("current_version", &self.current_version)
            .field("install_dir", &self.install_dir)
            .field("api_base_url", &self.api_base_url)
            .field("force_disabled", &self.force_disabled)
            .finish()
    }
}

impl GithubReleaseUpdateAdapter {
    /// Creates a production adapter targeting `https://api.github.com`.
    pub fn new(
        current_version: impl Into<String>,
        install_dir: Option<PathBuf>,
        clock: Arc<dyn ClockPort>,
        policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
    ) -> Self {
        Self {
            current_version: current_version.into(),
            install_dir,
            api_base_url: DEFAULT_API_BASE_URL.to_string(),
            clock,
            policy_override,
            cache: Mutex::new(None),
            force_disabled: false,
        }
    }

    /// Creates an adapter with an explicit `api_base_url` (used by loopback wire tests).
    pub fn with_api_base_url(
        current_version: impl Into<String>,
        install_dir: Option<PathBuf>,
        api_base_url: impl Into<String>,
        clock: Arc<dyn ClockPort>,
        policy_override: Arc<RwLock<Option<OutboundNetPolicy>>>,
    ) -> Self {
        Self {
            current_version: current_version.into(),
            install_dir,
            api_base_url: api_base_url.into(),
            clock,
            policy_override,
            cache: Mutex::new(None),
            force_disabled: false,
        }
    }

    fn resolve_repo(repo_override: Option<&str>) -> Result<String, PortError> {
        match repo_override {
            Some(raw) => validate_release_repo(raw),
            None => Ok(OFFICIAL_RELEASE_REPO.to_string()),
        }
    }

    fn can_self_update(&self) -> bool {
        self.install_dir
            .as_deref()
            .map(|d| detect_can_self_update(d).0)
            .unwrap_or(false)
    }

    fn rollback_available(&self) -> bool {
        let (_, _, bin_ext) = current_release_target();
        self.install_dir
            .as_deref()
            .map(|d| has_rollback_backup(d, bin_ext))
            .unwrap_or(false)
    }

    fn fetch_release_json(
        &self,
        repo: &str,
        target_version: Option<&str>,
        cancel: &dyn CancellationCheck,
    ) -> Result<github::GithubReleaseJson, PortError> {
        let url = match target_version.map(str::trim).filter(|s| !s.is_empty()) {
            Some(tag) => {
                let safe_tag = validate_release_tag(tag)?;
                format!(
                    "{}/repos/{repo}/releases/tags/{safe_tag}",
                    self.api_base_url
                )
            }
            None => format!("{}/repos/{repo}/releases/latest", self.api_base_url),
        };
        let policy_guard = self.policy_override.read().ok();
        let policy = policy_guard.as_deref().and_then(|g| g.as_ref());
        let raw = fetch_release_url(&url, MAX_RELEASE_JSON_BYTES, policy, cancel)?;
        parse_github_release_json(&raw)
    }

    fn asset_url_for(release: &github::GithubReleaseJson, asset_name: &str) -> Option<String> {
        release
            .assets
            .iter()
            .find(|a| a.name == asset_name)
            .map(|a| a.browser_download_url.clone())
    }
}

fn validate_release_tag(tag: &str) -> Result<String, PortError> {
    let trimmed = tag.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
    {
        return Err(PortError::new(
            port_error_codes::INVALID_INPUT,
            PortErrorCategory::InvalidInput,
            "release version tag contains disallowed characters",
            false,
        ));
    }
    Ok(trimmed.to_string())
}

impl ReleaseUpdatePort for GithubReleaseUpdateAdapter {
    fn check_latest(
        &self,
        req: &ReleaseCheckRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ReleaseCheckResult, PortError> {
        let repo = Self::resolve_repo(req.repo_override.as_deref())?;
        let install_dir_str = self.install_dir.as_ref().map(|p| p.display().to_string());
        let can_self_update = self.can_self_update();
        let rollback_available = self.rollback_available();

        if self.force_disabled || is_update_check_disabled_by_env() {
            let mut res = base_check_result(
                &self.current_version,
                &repo,
                install_dir_str,
                rollback_available,
                "Automatic update check disabled via P2A_DISABLE_UPDATE_CHECK",
            );
            res.disabled = true;
            res.can_self_update = can_self_update;
            res.checked_at_epoch_secs = self.clock.now_unix_secs();
            return Ok(res);
        }

        let now_secs = self.clock.now_unix_secs();
        if !req.force {
            if let Ok(guard) = self.cache.lock() {
                if let Some(cached) = guard.as_ref() {
                    if cached.repo == repo
                        && now_secs.saturating_sub(cached.result.checked_at_epoch_secs)
                            < CHECK_CACHE_TTL_SECS
                    {
                        let mut copy = cached.result.clone();
                        copy.can_self_update = can_self_update;
                        copy.rollback_available = rollback_available;
                        copy.install_dir = install_dir_str;
                        return Ok(copy);
                    }
                }
            }
        }

        let release = match self.fetch_release_json(&repo, None, cancel) {
            Ok(r) => r,
            Err(err) => {
                let mut res = base_check_result(
                    &self.current_version,
                    &repo,
                    install_dir_str,
                    rollback_available,
                    format!(
                        "Unable to reach GitHub Releases (offline or rate-limited): {}",
                        err.message
                    ),
                );
                res.offline = true;
                res.can_self_update = can_self_update;
                res.checked_at_epoch_secs = now_secs;
                return Ok(res);
            }
        };

        let latest_raw = release.tag_name.trim().to_string();
        let update_available = !release.draft
            && !release.prerelease
            && is_newer_version(&self.current_version, &latest_raw);
        let status_message = if update_available {
            format!(
                "New version {latest_raw} is available (current: {})",
                self.current_version
            )
        } else {
            format!("Up to date ({})", self.current_version)
        };
        let mut result = base_check_result(
            &self.current_version,
            &repo,
            install_dir_str,
            rollback_available,
            status_message,
        );
        result.latest_version = Some(latest_raw);
        result.update_available = update_available;
        result.can_self_update = can_self_update;
        result.release_url = release.html_url;
        result.release_notes = release.body;
        result.published_at = release.published_at;
        result.checked_at_epoch_secs = now_secs;

        if let Ok(mut guard) = self.cache.lock() {
            *guard = Some(CachedReleaseCheck {
                repo: repo.clone(),
                result: result.clone(),
            });
        }
        Ok(result)
    }

    fn apply_update(
        &self,
        req: &ReleaseApplyRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ReleaseApplyResult, PortError> {
        let repo = Self::resolve_repo(req.repo_override.as_deref())?;
        let Some(install_dir) = self.install_dir.as_deref() else {
            return Err(PortError::new(
                port_error_codes::NOT_CONFIGURED,
                PortErrorCategory::NotConfigured,
                "self-update install directory is unavailable in this environment",
                false,
            ));
        };
        let (ok, msg) = detect_can_self_update(install_dir);
        if !ok {
            return Err(PortError::policy_denied(msg));
        }
        let (target, archive_ext, bin_ext) = current_release_target();
        if target == "unsupported" {
            return Err(PortError::new(
                port_error_codes::NOT_SUPPORTED,
                PortErrorCategory::NotSupported,
                "unsupported host platform/architecture for self-update",
                false,
            ));
        }

        let release = self.fetch_release_json(&repo, req.target_version.as_deref(), cancel)?;
        let installed_version = release.tag_name.trim().to_string();
        let should_update = is_newer_version(&self.current_version, &installed_version)
            || (req.force && !installed_version.is_empty());
        if !should_update {
            return Err(PortError::new(
                port_error_codes::CONFLICT,
                PortErrorCategory::Conflict,
                format!(
                    "current version {} is already up to date with {installed_version}; pass force=true to reinstall",
                    self.current_version
                ),
                false,
            ));
        }

        let archive_name = format!("prompt2aws-{target}.{archive_ext}");
        let archive_url = Self::asset_url_for(&release, &archive_name).ok_or_else(|| {
            PortError::new(
                port_error_codes::NOT_FOUND,
                PortErrorCategory::NotFound,
                format!("release {installed_version} is missing expected asset '{archive_name}'"),
                false,
            )
        })?;
        let sums_url = Self::asset_url_for(&release, "SHA256SUMS.txt").ok_or_else(|| {
            PortError::new(
                port_error_codes::NOT_FOUND,
                PortErrorCategory::NotFound,
                format!("release {installed_version} is missing 'SHA256SUMS.txt'"),
                false,
            )
        })?;

        let policy_guard = self.policy_override.read().ok();
        let policy = policy_guard.as_deref().and_then(|g| g.as_ref());
        let sums_bytes = fetch_release_url(&sums_url, MAX_SHA256SUMS_BYTES, policy, cancel)?;
        let sums_text = String::from_utf8_lossy(&sums_bytes);
        let expected_sha = parse_sha256sums_for_asset(&sums_text, &archive_name)?;
        let archive_bytes =
            fetch_release_url(&archive_url, MAX_RELEASE_ARCHIVE_BYTES, policy, cancel)?;
        let verified_sha = verify_sha256_bytes(&archive_bytes, &expected_sha)?;

        let binaries = extract_release_binaries(&archive_bytes, archive_ext, bin_ext)?;
        let updated_binaries = stage_and_swap_binaries(install_dir, &binaries)?;

        if let Ok(mut guard) = self.cache.lock() {
            *guard = None;
        }
        Ok(build_apply_result(
            &self.current_version,
            &installed_version,
            target,
            &install_dir.display().to_string(),
            &verified_sha,
            updated_binaries,
            true,
        ))
    }

    fn rollback_update(&self) -> Result<ReleaseRollbackResult, PortError> {
        let Some(install_dir) = self.install_dir.as_deref() else {
            return Err(PortError::new(
                port_error_codes::NOT_CONFIGURED,
                PortErrorCategory::NotConfigured,
                "install directory is unavailable in this environment",
                false,
            ));
        };
        let (_, _, bin_ext) = current_release_target();
        let restored_binaries = rollback_swapped_binaries(install_dir, bin_ext)?;
        if let Ok(mut guard) = self.cache.lock() {
            *guard = None;
        }
        Ok(ReleaseRollbackResult {
            restored_binaries,
            install_dir: install_dir.display().to_string(),
            restart_recommended: true,
        })
    }
}

/// Convenience helper returning a Path-based staging cleanup for server binary paths.
pub fn cleanup_staging_for_executable(exe_path: &Path) {
    if let Some(dir) = exe_path.parent() {
        cleanup_stale_staging_dirs(dir);
    }
}
