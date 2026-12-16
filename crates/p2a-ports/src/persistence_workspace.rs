//! Pure workspace auxiliary file, waiver, and loopback runtime descriptor contracts (`ADR-023`, Wave S2 preparation).
//!
//! 100% pure Rust (`std` + `serde` + `crate::PortError`), zero filesystem, OS, Tokio, or network imports.

use serde::{Deserialize, Serialize};

use crate::PortError;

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
