//! Pure domain contracts for official GitHub Releases self-update & rollback (`v0.2.0`).
//!
//! Zero OS, network, clock, or runtime dependencies (`ADR-016`, `ADR-023`).

use serde::{Deserialize, Serialize};

use crate::error::PortError;
use crate::runtime_workspace::CancellationCheck;

/// Hardcoded canonical official repository for GitHub Releases self-update.
pub const OFFICIAL_RELEASE_REPO: &str = "quanbao2603/prompt2aws";

/// Request to check whether a newer official release is available.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseCheckRequest {
    #[serde(default)]
    pub force: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_override: Option<String>,
}

/// Result of checking GitHub Releases for the latest official version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub disabled: bool,
    pub offline: bool,
    pub can_self_update: bool,
    pub rollback_available: bool,
    pub repo: String,
    pub target: String,
    pub install_dir: Option<String>,
    pub release_url: Option<String>,
    pub release_notes: Option<String>,
    pub published_at: Option<String>,
    pub checked_at_epoch_secs: u64,
    pub status_message: String,
}

/// Request to download, verify SHA-256, and atomically swap installed binaries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseApplyRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_version: Option<String>,
    #[serde(default)]
    pub force: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_override: Option<String>,
}

/// Outcome of downloading, verifying, and atomically swapping release binaries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseApplyResult {
    pub previous_version: String,
    pub installed_version: String,
    pub target: String,
    pub install_dir: String,
    pub sha256: String,
    pub updated_binaries: Vec<String>,
    pub rollback_available: bool,
    pub restart_recommended: bool,
}

/// Outcome of rolling back binaries from `*.prev` backups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRollbackResult {
    pub restored_binaries: Vec<String>,
    pub install_dir: String,
    pub restart_recommended: bool,
}

/// Pure outbound port for checking and applying official GitHub Releases updates.
pub trait ReleaseUpdatePort: Send + Sync + std::fmt::Debug {
    /// Checks the latest release metadata without mutating local binaries.
    fn check_latest(
        &self,
        req: &ReleaseCheckRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ReleaseCheckResult, PortError>;

    /// Downloads, verifies SHA-256, extracts allowlisted binaries, and atomically swaps them.
    fn apply_update(
        &self,
        req: &ReleaseApplyRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ReleaseApplyResult, PortError>;

    /// Rolls back previously swapped binaries from `*.prev` backups.
    fn rollback_update(&self) -> Result<ReleaseRollbackResult, PortError>;
}
