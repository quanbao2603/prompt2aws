//! Path-safe workspace file store blocking traversal outside the allowlisted workspace root
//! and performing atomic temp-file + rename writes (`AGENTS.md` §15.5 & §16.0).

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use p2a_ports::{EntropySourcePort, PortError, WorkspaceFileReadPort};
use p2a_schema::{
    parse_json, parse_yaml, to_canonical_json, to_canonical_yaml, ArchitectureDocument,
};
use p2a_security::OsEntropySource;

use crate::error::{persistence_error_codes, PersistenceError};
use crate::workspace_files::WorkspaceFileReader;
use crate::workspace_fs_guard::{generate_staging_tag, write_file_bytes_atomic};

fn io_err(msg: impl Into<String>) -> PersistenceError {
    PersistenceError::coded(persistence_error_codes::IO_FAILED, msg)
}

fn traversal_err(msg: impl Into<String>) -> PersistenceError {
    PersistenceError::coded(persistence_error_codes::PATH_TRAVERSAL, msg)
}

fn validate_staged_relative_file_path(rel_file: &str) -> Result<PathBuf, PersistenceError> {
    if rel_file.is_empty() || rel_file.chars().any(|c| c.is_control()) {
        return Err(traversal_err(
            "staged file path must be non-empty and free of control characters",
        ));
    }
    let path = Path::new(rel_file);
    if path.is_absolute() {
        return Err(traversal_err(format!(
            "staged file path '{rel_file}' must be relative"
        )));
    }
    let mut clean = PathBuf::new();
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                clean.push(seg);
                has_normal = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(traversal_err(format!(
                    "path traversal rejected in staged file path '{rel_file}'"
                )));
            }
        }
    }
    if !has_normal {
        return Err(traversal_err(format!(
            "staged file path '{rel_file}' contains no filename component"
        )));
    }
    Ok(clean)
}

fn validate_target_directory_for_staging(abs_target: &Path) -> Result<(), PersistenceError> {
    if let Ok(meta) = fs::symlink_metadata(abs_target) {
        if meta.file_type().is_symlink() {
            return Err(traversal_err(format!(
                "symlink target directory rejected at '{}'",
                abs_target.display()
            )));
        }
        if !meta.is_dir() {
            return Err(io_err(format!(
                "target path '{}' exists and is not a directory",
                abs_target.display()
            )));
        }
    }
    Ok(())
}

fn populate_staged_directory(
    stage_dir: &Path,
    validated_files: &[(PathBuf, &[u8])],
) -> Result<(), PersistenceError> {
    fs::create_dir(stage_dir)
        .map_err(|err| io_err(format!("failed creating staging directory: {err}")))?;

    for (clean_rel, bytes) in validated_files {
        let dest = stage_dir.join(clean_rel);
        if let Some(parent) = dest.parent() {
            if let Err(err) = fs::create_dir_all(parent) {
                let _ = fs::remove_dir_all(stage_dir);
                return Err(io_err(format!(
                    "failed creating staged subdirectory: {err}"
                )));
            }
        }
        let write_res = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest)
            .and_then(|mut f| {
                f.write_all(bytes)?;
                f.sync_all()
            });
        if let Err(err) = write_res {
            let _ = fs::remove_dir_all(stage_dir);
            return Err(io_err(format!(
                "failed writing staged file '{}': {err}",
                clean_rel.display()
            )));
        }
    }
    Ok(())
}

fn swap_staged_directory(
    stage_dir: &Path,
    backup_dir: &Path,
    abs_target: &Path,
) -> Result<(), PersistenceError> {
    let had_existing = abs_target.exists();
    if had_existing {
        if let Err(err) = fs::rename(abs_target, backup_dir) {
            let _ = fs::remove_dir_all(stage_dir);
            return Err(io_err(format!(
                "failed backing up existing target directory before swap: {err}"
            )));
        }
    }

    if let Err(err) = fs::rename(stage_dir, abs_target) {
        if had_existing {
            let _ = fs::rename(backup_dir, abs_target);
        }
        let _ = fs::remove_dir_all(stage_dir);
        return Err(io_err(format!(
            "failed finalizing staged directory swap: {err}"
        )));
    }

    if had_existing {
        let _ = fs::remove_dir_all(backup_dir);
    }
    Ok(())
}

/// Workspace-scoped file store enforcing allowlist confinement and atomic writes.
#[derive(Clone)]
pub struct WorkspaceProjectStore {
    root: PathBuf,
    entropy: Arc<dyn EntropySourcePort>,
}

impl std::fmt::Debug for WorkspaceProjectStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceProjectStore")
            .field("root", &self.root)
            .finish()
    }
}

impl WorkspaceProjectStore {
    /// Opens (and creates if missing) a workspace directory using [`OsEntropySource`]
    /// and canonicalizes its root.
    pub fn new(root: &Path) -> Result<Self, PersistenceError> {
        Self::with_entropy(root, Arc::new(OsEntropySource))
    }

    /// Opens (and creates if missing) a workspace directory with an injected
    /// [`EntropySourcePort`] and canonicalizes its root (`ADR-016`, DIP).
    pub fn with_entropy(
        root: &Path,
        entropy: Arc<dyn EntropySourcePort>,
    ) -> Result<Self, PersistenceError> {
        fs::create_dir_all(root).map_err(|err| {
            io_err(format!(
                "failed creating workspace root '{}': {err}",
                root.display()
            ))
        })?;
        let canonical = fs::canonicalize(root)
            .map_err(|err| io_err(format!("failed canonicalizing workspace root: {err}")))?;
        Ok(Self {
            root: canonical,
            entropy,
        })
    }

    /// Opens an existing workspace directory using [`OsEntropySource`] WITHOUT creating it.
    pub fn open_existing(root: &Path) -> Result<Self, PersistenceError> {
        Self::open_existing_with_entropy(root, Arc::new(OsEntropySource))
    }

    /// Opens an existing workspace directory with an injected [`EntropySourcePort`] WITHOUT creating it.
    pub fn open_existing_with_entropy(
        root: &Path,
        entropy: Arc<dyn EntropySourcePort>,
    ) -> Result<Self, PersistenceError> {
        if !root.is_dir() {
            return Err(PersistenceError::coded(
                persistence_error_codes::NOT_FOUND,
                format!(
                    "workspace root '{}' does not exist or is not a directory",
                    root.display()
                ),
            ));
        }
        let canonical = fs::canonicalize(root)
            .map_err(|err| io_err(format!("failed canonicalizing workspace root: {err}")))?;
        Ok(Self {
            root: canonical,
            entropy,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn entropy(&self) -> &Arc<dyn EntropySourcePort> {
        &self.entropy
    }

    /// Resolves a relative path strictly inside `self.root`, rejecting absolute paths,
    /// `..` parent traversals, NUL/control characters, and symlink escapes.
    pub fn resolve_safe_path(&self, rel: &Path) -> Result<PathBuf, PersistenceError> {
        let raw_str = rel.to_string_lossy();
        if raw_str.is_empty() || raw_str.chars().any(|c| c.is_control()) {
            return Err(traversal_err(
                "path must be non-empty and free of control characters",
            ));
        }
        if rel.is_absolute() {
            return Err(traversal_err(
                "absolute paths are forbidden; supply a workspace-relative path",
            ));
        }

        let mut normalized = self.root.clone();
        for comp in rel.components() {
            match comp {
                Component::Normal(seg) => {
                    normalized.push(seg);
                    // Reject any existing symlink or Windows junction / reparse point whose target escapes root.
                    if let Ok(meta) = fs::symlink_metadata(&normalized) {
                        if meta.file_type().is_symlink() {
                            return Err(traversal_err(format!(
                                "symlink/reparse traversal rejected at '{}'",
                                normalized.display()
                            )));
                        }
                        if let Ok(canon) = fs::canonicalize(&normalized) {
                            if !canon.starts_with(&self.root) {
                                return Err(traversal_err(
                                    "path component escapes workspace root allowlist",
                                ));
                            }
                        }
                    }
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(traversal_err(format!(
                        "path traversal rejected for '{}'",
                        rel.display()
                    )));
                }
            }
        }

        // Verify the nearest existing ancestor stays inside `self.root` (defeats symlinks).
        let mut check = normalized.as_path();
        while !check.exists() {
            let Some(parent) = check.parent() else {
                break;
            };
            check = parent;
        }
        if check.exists() {
            let canon_ancestor = fs::canonicalize(check)
                .map_err(|err| io_err(format!("failed checking ancestor path: {err}")))?;
            if !canon_ancestor.starts_with(&self.root) {
                return Err(traversal_err(
                    "resolved path escapes workspace root allowlist",
                ));
            }
        }
        Ok(normalized)
    }

    /// Reads and parses a `.p2a.yaml` or `.p2a.json` file inside the workspace.
    pub fn read_document(&self, rel: &Path) -> Result<ArchitectureDocument, PersistenceError> {
        let abs = self.resolve_safe_path(rel)?;
        let text = fs::read_to_string(&abs)
            .map_err(|err| io_err(format!("failed reading '{}': {err}", rel.display())))?;
        let is_json = abs
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        let parsed = if is_json {
            parse_json(&text)
        } else {
            parse_yaml(&text)
        };
        parsed.map_err(|err| {
            PersistenceError::coded(
                persistence_error_codes::SERIALIZATION_FAILED,
                err.to_string(),
            )
        })
    }

    /// Atomically writes a canonical `.p2a.yaml` or `.p2a.json` file inside the workspace.
    pub fn write_document(
        &self,
        rel: &Path,
        doc: &ArchitectureDocument,
    ) -> Result<PathBuf, PersistenceError> {
        let is_json = rel
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        let text = if is_json {
            to_canonical_json(doc)
        } else {
            to_canonical_yaml(doc)
        }
        .map_err(|err| {
            PersistenceError::coded(
                persistence_error_codes::SERIALIZATION_FAILED,
                err.to_string(),
            )
        })?;
        self.write_bytes_atomic(rel, text.as_bytes())
    }

    /// Atomically writes arbitrary bytes to a workspace-relative path:
    /// unique temp file (`pid + monotonic counter + CSPRNG nonce`) -> `write_all` + `sync_all`
    /// -> backup existing -> rename -> rollback on error (`P1-5`).
    pub fn write_bytes_atomic(
        &self,
        rel: &Path,
        bytes: &[u8],
    ) -> Result<PathBuf, PersistenceError> {
        let abs = self.resolve_safe_path(rel)?;
        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| io_err(format!("failed creating parent directory: {err}")))?;
        }
        write_file_bytes_atomic(&abs, bytes, self.entropy.as_ref()).map_err(|err| {
            let code = if err.code == p2a_ports::port_error_codes::CSPRNG_UNAVAILABLE {
                persistence_error_codes::CSPRNG_UNAVAILABLE
            } else if err.category == p2a_ports::PortErrorCategory::PolicyDenied {
                persistence_error_codes::PATH_TRAVERSAL
            } else {
                persistence_error_codes::IO_FAILED
            };
            PersistenceError::coded(code, err.message)
        })?;
        Ok(abs)
    }

    /// Atomically writes a complete multi-file directory (e.g. a Terraform HCL bundle) under
    /// `target_dir` using a unique sibling staging directory, per-file `sync_all`, and atomic
    /// backup-and-swap with full rollback on error (`P1-5`, `AGENTS.md` §16.0).
    pub fn write_directory_staged(
        &self,
        target_dir: &Path,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<(), PersistenceError> {
        let abs_target = self.resolve_safe_path(target_dir)?;
        if abs_target == self.root {
            return Err(traversal_err(
                "target_dir must name a subdirectory inside the workspace, not the workspace root itself",
            ));
        }

        // Validate every relative file path BEFORE touching the filesystem.
        let mut validated_files: Vec<(PathBuf, &[u8])> = Vec::with_capacity(files.len());
        for (rel_name, bytes) in files {
            let clean_rel = validate_staged_relative_file_path(rel_name)?;
            validated_files.push((clean_rel, bytes.as_slice()));
        }

        if let Some(parent) = abs_target.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                io_err(format!(
                    "failed creating parent directory for staged output: {err}"
                ))
            })?;
        }
        validate_target_directory_for_staging(&abs_target)?;

        let dir_name = abs_target
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("p2a-dir");
        let tag = generate_staging_tag(self.entropy.as_ref())?;
        let stage_dir = abs_target.with_file_name(format!(".{dir_name}.{tag}.p2a-stage"));
        let backup_dir = abs_target.with_file_name(format!(".{dir_name}.{tag}.p2a-bak"));

        populate_staged_directory(&stage_dir, &validated_files)?;
        swap_staged_directory(&stage_dir, &backup_dir, &abs_target)
    }
}

impl WorkspaceFileReadPort for WorkspaceProjectStore {
    fn read_bounded_rel_file(&self, rel_path: &str, max_bytes: usize) -> Result<String, PortError> {
        WorkspaceFileReader::new(&self.root).read_bounded_rel_file(rel_path, max_bytes)
    }

    fn exists_no_symlink(&self, rel_path: &str) -> Result<bool, PortError> {
        WorkspaceFileReader::new(&self.root).exists_no_symlink(rel_path)
    }
}
