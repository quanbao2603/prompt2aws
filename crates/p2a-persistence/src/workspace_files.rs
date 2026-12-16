//! Canonical symlink-safe bounded workspace file reader implementing
//! `p2a_ports::WorkspaceFileReadPort` (`ADR-023`).

use std::path::{Path, PathBuf};

use p2a_ports::{PortError, WorkspaceFileReadPort};

use crate::error::{persistence_error_codes, PersistenceError};
use crate::workspace_fs_guard::{
    inspect_non_symlink_root, normalize_workspace_rel_segments, read_bounded_regular_utf8,
    walk_existing_file_no_symlink, WalkOutcome,
};

/// Bounded, symlink/NTFS-reparse-safe reader confined strictly to a workspace root directory.
#[derive(Debug, Clone)]
pub struct WorkspaceFileReader {
    root: PathBuf,
}

impl WorkspaceFileReader {
    /// Creates a reader scoped to `root` (validating non-symlink root containment lazily on access).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Opens an existing non-symlink workspace root directory and canonicalizes its path.
    pub fn open_existing(root: &Path) -> Result<Self, PersistenceError> {
        match inspect_non_symlink_root(root) {
            Ok(Some(canon)) => Ok(Self { root: canon }),
            Ok(None) => Err(PersistenceError::coded(
                persistence_error_codes::NOT_FOUND,
                format!(
                    "workspace root '{}' does not exist or is not a directory",
                    root.display()
                ),
            )),
            Err(port_err) => Err(PersistenceError::coded(
                persistence_error_codes::PATH_TRAVERSAL,
                port_err.message,
            )),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl WorkspaceFileReadPort for WorkspaceFileReader {
    fn read_bounded_rel_file(&self, rel_path: &str, max_bytes: usize) -> Result<String, PortError> {
        let segs = normalize_workspace_rel_segments(rel_path)?;
        let Some(canon_root) = inspect_non_symlink_root(&self.root)? else {
            return Err(PortError::not_found(format!(
                "workspace file '{rel_path}' not found (workspace root absent)"
            )));
        };
        match walk_existing_file_no_symlink(&canon_root, &segs, rel_path)? {
            WalkOutcome::Missing => Err(PortError::not_found(format!(
                "workspace file '{rel_path}' not found"
            ))),
            WalkOutcome::NotRegularFile => Err(PortError::policy_denied(format!(
                "workspace path '{rel_path}' is not a regular file"
            ))),
            WalkOutcome::RegularFile(canon_file) => {
                read_bounded_regular_utf8(&canon_file, max_bytes, rel_path)
            }
        }
    }

    fn exists_no_symlink(&self, rel_path: &str) -> Result<bool, PortError> {
        let segs = normalize_workspace_rel_segments(rel_path)?;
        let Some(canon_root) = inspect_non_symlink_root(&self.root)? else {
            return Ok(false);
        };
        match walk_existing_file_no_symlink(&canon_root, &segs, rel_path)? {
            WalkOutcome::RegularFile(_) => Ok(true),
            WalkOutcome::Missing | WalkOutcome::NotRegularFile => Ok(false),
        }
    }
}
