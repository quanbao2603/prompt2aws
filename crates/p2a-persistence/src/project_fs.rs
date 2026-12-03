//! Path-safe workspace file store blocking traversal outside the allowlisted workspace root
//! and performing atomic temp-file + rename writes (`AGENTS.md` §15.5 & §16.0).

use std::fs;
use std::path::{Component, Path, PathBuf};

use p2a_schema::{
    parse_json, parse_yaml, to_canonical_json, to_canonical_yaml, ArchitectureDocument,
};

use crate::error::{persistence_error_codes, PersistenceError};

/// Workspace-scoped file store enforcing allowlist confinement and atomic writes.
#[derive(Debug, Clone)]
pub struct WorkspaceProjectStore {
    root: PathBuf,
}

impl WorkspaceProjectStore {
    /// Opens (and creates if missing) a workspace directory and canonicalizes its root.
    pub fn new(root: &Path) -> Result<Self, PersistenceError> {
        fs::create_dir_all(root).map_err(|err| {
            PersistenceError::coded(
                persistence_error_codes::IO_FAILED,
                format!("failed creating workspace root '{}': {err}", root.display()),
            )
        })?;
        let canonical = fs::canonicalize(root).map_err(|err| {
            PersistenceError::coded(
                persistence_error_codes::IO_FAILED,
                format!("failed canonicalizing workspace root: {err}"),
            )
        })?;
        Ok(Self { root: canonical })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves a relative path strictly inside `self.root`, rejecting absolute paths,
    /// `..` parent traversals, NUL/control characters, and symlink escapes.
    pub fn resolve_safe_path(&self, rel: &Path) -> Result<PathBuf, PersistenceError> {
        let raw_str = rel.to_string_lossy();
        if raw_str.is_empty() || raw_str.chars().any(|c| c.is_control()) {
            return Err(PersistenceError::coded(
                persistence_error_codes::PATH_TRAVERSAL,
                "path must be non-empty and free of control characters",
            ));
        }
        if rel.is_absolute() {
            return Err(PersistenceError::coded(
                persistence_error_codes::PATH_TRAVERSAL,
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
                            return Err(PersistenceError::coded(
                                persistence_error_codes::PATH_TRAVERSAL,
                                format!(
                                    "symlink/reparse traversal rejected at '{}'",
                                    normalized.display()
                                ),
                            ));
                        }
                        if let Ok(canon) = fs::canonicalize(&normalized) {
                            if !canon.starts_with(&self.root) {
                                return Err(PersistenceError::coded(
                                    persistence_error_codes::PATH_TRAVERSAL,
                                    "path component escapes workspace root allowlist",
                                ));
                            }
                        }
                    }
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(PersistenceError::coded(
                        persistence_error_codes::PATH_TRAVERSAL,
                        format!("path traversal rejected for '{}'", rel.display()),
                    ));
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
            let canon_ancestor = fs::canonicalize(check).map_err(|err| {
                PersistenceError::coded(
                    persistence_error_codes::IO_FAILED,
                    format!("failed checking ancestor path: {err}"),
                )
            })?;
            if !canon_ancestor.starts_with(&self.root) {
                return Err(PersistenceError::coded(
                    persistence_error_codes::PATH_TRAVERSAL,
                    "resolved path escapes workspace root allowlist",
                ));
            }
        }
        Ok(normalized)
    }

    /// Reads and parses a `.p2a.yaml` or `.p2a.json` file inside the workspace.
    pub fn read_document(&self, rel: &Path) -> Result<ArchitectureDocument, PersistenceError> {
        let abs = self.resolve_safe_path(rel)?;
        let text = fs::read_to_string(&abs).map_err(|err| {
            PersistenceError::coded(
                persistence_error_codes::IO_FAILED,
                format!("failed reading '{}': {err}", rel.display()),
            )
        })?;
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
    /// temp file -> write_all + fsync (`sync_all`) -> backup existing -> rename -> rollback on error (Refactor R4).
    pub fn write_bytes_atomic(
        &self,
        rel: &Path,
        bytes: &[u8],
    ) -> Result<PathBuf, PersistenceError> {
        use std::io::Write as _;

        let abs = self.resolve_safe_path(rel)?;
        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                PersistenceError::coded(
                    persistence_error_codes::IO_FAILED,
                    format!("failed creating parent directory: {err}"),
                )
            })?;
        }
        let fname = abs
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("p2a-file");
        let pid = std::process::id();
        let tmp = abs.with_file_name(format!(".{fname}.{pid}.p2a-tmp"));
        let bak = abs.with_file_name(format!(".{fname}.{pid}.p2a-bak"));

        {
            let mut file = fs::File::create(&tmp).map_err(|err| {
                PersistenceError::coded(
                    persistence_error_codes::IO_FAILED,
                    format!("failed staging atomic write: {err}"),
                )
            })?;
            file.write_all(bytes).map_err(|err| {
                let _ = fs::remove_file(&tmp);
                PersistenceError::coded(
                    persistence_error_codes::IO_FAILED,
                    format!("failed writing staged bytes: {err}"),
                )
            })?;
            file.sync_all().map_err(|err| {
                let _ = fs::remove_file(&tmp);
                PersistenceError::coded(
                    persistence_error_codes::IO_FAILED,
                    format!("failed fsyncing staged write: {err}"),
                )
            })?;
        }

        let had_existing = abs.exists();
        if had_existing {
            let _ = fs::remove_file(&bak);
            if let Err(err) = fs::rename(&abs, &bak) {
                let _ = fs::remove_file(&tmp);
                return Err(PersistenceError::coded(
                    persistence_error_codes::IO_FAILED,
                    format!("failed backing up target before atomic swap: {err}"),
                ));
            }
        }

        if let Err(err) = fs::rename(&tmp, &abs) {
            if had_existing {
                let _ = fs::rename(&bak, &abs);
            }
            let _ = fs::remove_file(&tmp);
            return Err(PersistenceError::coded(
                persistence_error_codes::IO_FAILED,
                format!("failed finalizing atomic rename: {err}"),
            ));
        }

        if had_existing {
            let _ = fs::remove_file(&bak);
        }
        Ok(abs)
    }
}
