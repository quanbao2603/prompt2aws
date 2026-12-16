//! Workspace-bounded IaC file access port (`AGENTS.md` §15.5, `ADR-017`).

use serde::{Deserialize, Serialize};

use crate::error::PortError;

/// Hard limit for bounded workspace IaC reads/writes (`WL-5` / 5C).
pub const MAX_IAC_FILE_BYTES: usize = 512 * 1024;
/// Maximum workspace IaC file entries returned in a single listing (`WL-5` / 5C).
pub const MAX_IAC_LIST_FILES: usize = 200;
/// Maximum relative directory depth scanned in workspace IaC listing (`WL-5` / 5C).
pub const MAX_IAC_DIR_DEPTH: usize = 6;

/// Metadata entry for an allowlisted workspace IaC file (100% pure `&str`/`String`, zero OS dependencies).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceIacFileEntry {
    pub rel_path: String,
    pub size_bytes: u64,
    pub extension: String,
}

/// Workspace-bounded read-only IaC file access port (`AGENTS.md` §15.5, `ADR-023`).
pub trait WorkspaceIacReader: Send + Sync {
    /// Enumerates workspace `.tf`, `.tfvars`, `.yaml`, `.yml`, `.json` files under symlink/size/depth caps.
    fn list_iac_files(
        &self,
        max_files: usize,
        max_depth: usize,
    ) -> Result<Vec<WorkspaceIacFileEntry>, PortError>;

    /// Reads one bounded workspace-relative IaC file up to `max_bytes`.
    fn read_bounded_iac_file(&self, rel_path: &str, max_bytes: usize) -> Result<String, PortError>;
}

/// Workspace-bounded atomic IaC writer port (`ADR-017`, `F-R17-11`, `ADR-023`).
pub trait WorkspaceIacWriter: Send + Sync {
    /// Atomically stages, fsyncs, and promotes one or more workspace IaC files with backup & full
    /// rollback on error (`ADR-017`, `F-R17-11`: required method, zero silent sequential fallback).
    fn write_iac_files_atomic(&self, files: &[(String, String)]) -> Result<(), PortError>;
}
