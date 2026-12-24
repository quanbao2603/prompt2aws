//! Pure runtime-agnostic cancellation, clock, network state, catalog sync, IaC validator, workspace auxiliary contracts, and audit record.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use p2a_schema::catalog::GeneratedCatalog;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PortError;
/// Pure cooperative cancellation probe implemented by callers or runtime adapters.
pub trait CancellationCheck: Send + Sync {
    /// Returns `true` once the caller has requested cancellation.
    fn is_cancelled(&self) -> bool;
}

/// Convenience cancellation probe that never cancels.
#[derive(Debug, Clone, Copy, Default)]
pub struct NeverCancelled;

impl CancellationCheck for NeverCancelled {
    fn is_cancelled(&self) -> bool {
        false
    }
}

/// Thread-safe, runtime-independent cancellation flag backed by `Arc<AtomicBool>`.
#[derive(Debug, Clone, Default)]
pub struct AtomicCancelFlag {
    flag: Arc<AtomicBool>,
}

impl AtomicCancelFlag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }
}

impl CancellationCheck for AtomicCancelFlag {
    fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// Pure outbound port for monotonic elapsed milliseconds and Unix epoch seconds (`ADR-022`).
pub trait ClockPort: Send + Sync {
    /// Returns monotonically non-decreasing milliseconds from a process- or test-local epoch.
    fn now_monotonic_ms(&self) -> u64;

    /// Returns current Unix epoch timestamp in whole seconds.
    fn now_unix_secs(&self) -> u64;
}

impl<T: ClockPort + ?Sized> ClockPort for Arc<T> {
    fn now_monotonic_ms(&self) -> u64 {
        (**self).now_monotonic_ms()
    }

    fn now_unix_secs(&self) -> u64 {
        (**self).now_unix_secs()
    }
}

/// Deterministic, thread-safe clock for tests and pure-core defaults without OS clocks.
#[derive(Debug, Default)]
pub struct FixedClock {
    monotonic_ms: AtomicU64,
    unix_secs: AtomicU64,
}

impl FixedClock {
    /// Creates a deterministic clock initialized at `(monotonic_ms, unix_secs)`.
    pub fn new(monotonic_ms: u64, unix_secs: u64) -> Self {
        Self {
            monotonic_ms: AtomicU64::new(monotonic_ms),
            unix_secs: AtomicU64::new(unix_secs),
        }
    }

    /// Creates a deterministic clock initialized at `monotonic_ms = 0` and `unix_secs`.
    pub fn at_epoch_secs(unix_secs: u64) -> Self {
        Self::new(0, unix_secs)
    }

    /// Creates a deterministic clock initialized at `(0, 0)`.
    pub fn zero() -> Self {
        Self::new(0, 0)
    }

    /// Sets the monotonic millisecond counter to `ms`.
    pub fn set_monotonic_ms(&self, ms: u64) {
        self.monotonic_ms.store(ms, Ordering::SeqCst);
    }

    /// Advances the monotonic millisecond counter by `delta_ms` (saturating on overflow)
    /// and returns the updated timestamp in milliseconds.
    pub fn advance_ms(&self, delta_ms: u64) -> u64 {
        let mut current = self.monotonic_ms.load(Ordering::SeqCst);
        loop {
            let next = current.saturating_add(delta_ms);
            match self.monotonic_ms.compare_exchange(
                current,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return next,
                Err(observed) => current = observed,
            }
        }
    }

    /// Sets the Unix epoch seconds value.
    pub fn set_unix_secs(&self, secs: u64) {
        self.unix_secs.store(secs, Ordering::SeqCst);
    }

    /// Advances the Unix epoch seconds counter by `delta_secs` (saturating on overflow)
    /// and returns the updated timestamp in seconds.
    pub fn advance_secs(&self, delta_secs: u64) -> u64 {
        let mut current = self.unix_secs.load(Ordering::SeqCst);
        loop {
            let next = current.saturating_add(delta_secs);
            match self
                .unix_secs
                .compare_exchange(current, next, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return next,
                Err(observed) => current = observed,
            }
        }
    }
}

impl ClockPort for FixedClock {
    fn now_monotonic_ms(&self) -> u64 {
        self.monotonic_ms.load(Ordering::SeqCst)
    }

    fn now_unix_secs(&self) -> u64 {
        self.unix_secs.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{ClockPort, FixedClock};

    #[test]
    fn fixed_clock_tracks_deterministic_monotonic_and_unix_time() {
        let clock = FixedClock::new(100, 1_700_000_000);
        let dyn_clock: Arc<dyn ClockPort> = Arc::new(clock);
        assert_eq!(dyn_clock.now_monotonic_ms(), 100);
        assert_eq!(dyn_clock.now_unix_secs(), 1_700_000_000);

        let concrete = FixedClock::at_epoch_secs(42);
        assert_eq!(concrete.now_monotonic_ms(), 0);
        assert_eq!(concrete.now_unix_secs(), 42);
        assert_eq!(concrete.advance_ms(250), 250);
        assert_eq!(concrete.now_monotonic_ms(), 250);
        assert_eq!(concrete.advance_secs(8), 50);
        concrete.set_monotonic_ms(u64::MAX - 5);
        assert_eq!(concrete.advance_ms(100), u64::MAX);
        concrete.set_unix_secs(u64::MAX - 2);
        assert_eq!(concrete.advance_secs(10), u64::MAX);

        let zero = FixedClock::zero();
        assert_eq!(zero.now_monotonic_ms(), 0);
        assert_eq!(zero.now_unix_secs(), 0);
    }
}

/// Honest declaration of whether a capability runs offline or needs network access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkState {
    LocalOnly,
    OnlineRequired,
    OnlineOptional,
    PendingSync,
    FailedRetryable,
    RequiresApproval,
}

/// Verified outcome of syncing or loading the official AWS Architecture Icons catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSyncResult {
    pub catalog: GeneratedCatalog,
    /// Relative asset path -> verified SVG bytes (empty when running metadata-only).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assets: BTreeMap<String, Vec<u8>>,
    /// Display path or origin of the cache (e.g. `~/.prompt2aws/icons` or `"embedded"`).
    pub cache_location: String,
    /// Asset availability mode (`"with-assets"` or `"metadata-only"`).
    pub asset_mode: String,
    /// SHA-256 hex digest of the source icon archive.
    pub archive_sha256: String,
    /// Deterministic `content_hash` verified against `catalog.content_hash`.
    pub content_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    pub total_icons: usize,
    pub svg_assets_count: usize,
    /// `true` when existing local cache already matched `content_hash` and required no rewrite.
    pub unchanged: bool,
}

/// Read-only local cache loader for verified AWS icon catalog data (`P1-3`, `ADR-023`).
pub trait CatalogCacheReader: Send + Sync {
    /// Loads the currently cached `GeneratedCatalog` + verified SVG assets (verifying
    /// `content_hash` integrity). Returns `Ok(None)` when no local cache is present.
    fn load_cached_catalog(&self) -> Result<Option<CatalogSyncResult>, PortError>;
}

/// Remote outbound port for downloading and verifying official AWS icons (`P1-3`, `ADR-023`).
pub trait CatalogRemoteSyncer: Send + Sync {
    /// Downloads the latest official AWS icon archive (SSRF-guarded), verifies checksums
    /// and `content_hash`, atomically stages into local cache, and returns the verified result.
    fn sync_official_aws_icons(
        &self,
        cancel: &dyn CancellationCheck,
    ) -> Result<CatalogSyncResult, PortError>;
}

/// Outbound port for importing a local official AWS Architecture Icons ZIP archive (`S2-7`).
pub trait CatalogArchiveSyncPort: Send + Sync {
    /// Parses, verifies, and stages verified SVG icons and `generated_catalog` from local ZIP bytes.
    fn sync_from_archive_bytes(&self, archive_bytes: &[u8])
        -> Result<CatalogSyncResult, PortError>;
}

/// Single-purpose outbound port for resolving path-safe AWS SVG icon bytes (`P1-3`).
pub trait IconAssetResolverPort: Send + Sync {
    fn resolve_svg_bytes(&self, asset_path: &str) -> Result<Option<Vec<u8>>, PortError>;
    fn asset_mode_str(&self) -> &'static str;
}

pub const DEFAULT_IAC_CLI_TIMEOUT_SECS: u64 = 20;
pub const MAX_IAC_CLI_OUTPUT_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IacCliValidationRequest {
    pub files: BTreeMap<String, String>,
    pub timeout_secs: u64,
    pub max_output_bytes: usize,
    #[serde(default)]
    pub plugin_dir: Option<String>,
}

impl Default for IacCliValidationRequest {
    fn default() -> Self {
        Self {
            files: BTreeMap::new(),
            timeout_secs: DEFAULT_IAC_CLI_TIMEOUT_SECS,
            max_output_bytes: MAX_IAC_CLI_OUTPUT_BYTES,
            plugin_dir: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IacCliValidationOutcome {
    pub valid: bool,
    pub exit_code: i32,
    pub stdout_redacted: String,
    pub stderr_redacted: String,
    pub runner_version: String,
}

/// Optional read-only IaC CLI validator port (implemented by sandboxed adapter in `p2a-adapters`).
///
/// Callers in `p2a-application` MUST run offline static security validation (`p2a_iac::validate_hcl_files`)
/// BEFORE invoking this port so outbound adapters never depend on `p2a-iac` (`P1-2`).
pub trait IacCliValidatorPort: Send + Sync {
    fn validate_hcl(
        &self,
        request: &IacCliValidationRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacCliValidationOutcome, PortError>;
}

/// Bounded read-only access to workspace-relative regular non-symlink files.
pub trait WorkspaceFileReadPort: Send + Sync {
    /// Reads a workspace-relative UTF-8 regular non-symlink file capped at `max_bytes`.
    fn read_bounded_rel_file(&self, rel_path: &str, max_bytes: usize) -> Result<String, PortError>;

    /// Returns `true` iff the workspace-relative path exists as a regular non-symlink file.
    fn exists_no_symlink(&self, rel_path: &str) -> Result<bool, PortError>;
}

/// Pure representation of an architecture policy waiver persisted in the workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceWaiverRecord {
    pub waiver_id: String,
    pub finding_id: String,
    pub reason: String,
    pub owner: String,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: u64,
    pub approved_by: String,
    pub source_revision: u64,
}

/// Workspace storage contract for Well-Architected / guardrail waivers.
pub trait WorkspaceWaiverPort: Send + Sync {
    /// Loads waivers from `rel_path`, returning `(file_existed, waivers)`.
    fn load_waivers(&self, rel_path: &str)
        -> Result<(bool, Vec<WorkspaceWaiverRecord>), PortError>;

    /// Atomically persists validated waivers to `rel_path`.
    fn save_waivers_atomic(
        &self,
        rel_path: &str,
        waivers: &[WorkspaceWaiverRecord],
    ) -> Result<(), PortError>;
}

/// Pure DTO for `.prompt2aws/server-runtime.json` without exposing secrets or host paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRuntimeDescriptor {
    pub schema_version: u32,
    pub workspace_id: String,
    pub pid: u32,
    pub instance_id: String,
    pub host: String,
    pub port: u16,
    pub web_url: String,
    #[serde(default)]
    pub mcp_http_enabled: bool,
    #[serde(alias = "started_at")]
    pub started_at_epoch_secs: u64,
}

/// Workspace persistence contract for the companion loopback server runtime descriptor.
pub trait WorkspaceRuntimeDescriptorPort: Send + Sync {
    /// Writes or atomically replaces the workspace loopback runtime descriptor.
    fn write_descriptor(&self, descriptor: &WorkspaceRuntimeDescriptor) -> Result<(), PortError>;

    /// Reads the workspace loopback runtime descriptor if present.
    fn read_descriptor(&self) -> Result<Option<WorkspaceRuntimeDescriptor>, PortError>;

    /// Removes the workspace loopback runtime descriptor when owned by `expected_instance_id`.
    fn cleanup_descriptor(&self, expected_instance_id: &str) -> Result<(), PortError>;
}

/// Redacted structured audit record (`AGENTS.md` Â§10 & Â§15.8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditEventRecord {
    pub event_id: String,
    pub document_id: Option<String>,
    pub actor: String,
    pub action: String,
    pub status: String,
    pub details_redacted: Value,
    pub created_at_epoch_secs: u64,
}
