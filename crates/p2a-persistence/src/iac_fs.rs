//! Workspace-bounded IaC file port implementation (`WL-5` / 5C, `AGENTS.md` §15.5).
//!
//! Enforces strict root containment, symlinks/junction rejection, allowlisted extensions
//! (`.tf/.tfvars/.json/.yaml/.yml`), `MAX_IAC_FILE_BYTES = 512 KiB`, `MAX_IAC_LIST_FILES = 200`,
//! `MAX_IAC_DIR_DEPTH = 6`, atomic multi-file rollback, and `Redactor` secret scrubbing.

use std::fs::{self, File};
use std::io::Read as _;
use std::path::PathBuf;

use p2a_ports::{
    port_error_codes, PortError, PortErrorCategory, WorkspaceIacFileEntry, WorkspaceIacFilePort,
    MAX_IAC_DIR_DEPTH, MAX_IAC_FILE_BYTES, MAX_IAC_LIST_FILES,
};
use p2a_security::Redactor;

use crate::error::{persistence_error_codes, PersistenceError};
use crate::iac_fs_path::{format_rel_forward, is_allowlisted_ext, validate_iac_rel_path};
use crate::project_fs::WorkspaceProjectStore;

fn io_err(msg: String) -> PortError {
    PortError::from(PersistenceError::coded(
        persistence_error_codes::IO_FAILED,
        msg,
    ))
}

fn size_err(rel_path: &str, limit: usize) -> PortError {
    PortError::new(
        port_error_codes::SIZE_LIMIT,
        PortErrorCategory::SizeLimit,
        format!("IaC file '{rel_path}' exceeds {limit} byte limit"),
        false,
    )
}

struct StagedIacWrite {
    clean_rel: PathBuf,
    abs: PathBuf,
    backup: Option<Vec<u8>>,
    bytes: Vec<u8>,
}

impl WorkspaceIacFilePort for WorkspaceProjectStore {
    fn list_iac_files(
        &self,
        max_files: usize,
        max_depth: usize,
    ) -> Result<Vec<WorkspaceIacFileEntry>, PortError> {
        let cap_files = max_files.clamp(1, MAX_IAC_LIST_FILES);
        let cap_depth = max_depth.clamp(1, MAX_IAC_DIR_DEPTH);
        let mut out = Vec::new();
        let mut stack: Vec<(PathBuf, PathBuf, usize)> =
            vec![(self.root().to_path_buf(), PathBuf::new(), 0)];

        while let Some((abs_dir, rel_dir, depth)) = stack.pop() {
            let Ok(entries) = fs::read_dir(&abs_dir) else {
                continue;
            };
            let mut dir_items: Vec<_> = entries.flatten().collect();
            dir_items.sort_by_key(|e| e.file_name());
            for entry in dir_items {
                if out.len() >= cap_files {
                    break;
                }
                let name_os = entry.file_name();
                let Some(name) = name_os.to_str() else {
                    continue;
                };
                if name.starts_with('.') || name == "target" || name == "node_modules" {
                    continue;
                }
                let abs_path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&abs_path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                let next_rel = rel_dir.join(name);
                if meta.is_dir() {
                    if depth + 1 < cap_depth {
                        if let Ok(canon) = fs::canonicalize(&abs_path) {
                            if canon.starts_with(self.root()) {
                                stack.push((abs_path, next_rel, depth + 1));
                            }
                        }
                    }
                    continue;
                }
                if meta.is_file() && meta.len() <= MAX_IAC_FILE_BYTES as u64 {
                    let ext = abs_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_lowercase())
                        .unwrap_or_default();
                    if is_allowlisted_ext(&ext) {
                        if let Some(rel_str) = format_rel_forward(&next_rel) {
                            out.push(WorkspaceIacFileEntry {
                                rel_path: rel_str,
                                size_bytes: meta.len(),
                                extension: ext,
                            });
                        }
                    }
                }
            }
        }
        out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        out.truncate(cap_files);
        Ok(out)
    }

    fn read_bounded_iac_file(&self, rel_path: &str, max_bytes: usize) -> Result<String, PortError> {
        let (clean_rel, _) = validate_iac_rel_path(rel_path)?;
        let abs = self
            .resolve_safe_path(&clean_rel)
            .map_err(PortError::from)?;
        let meta = fs::symlink_metadata(&abs).map_err(|err| {
            PortError::not_found(format!("IaC file '{rel_path}' not found: {err}"))
        })?;
        if meta.file_type().is_symlink() {
            return Err(PortError::policy_denied(format!(
                "symlink target rejected for '{rel_path}'"
            )));
        }
        if !meta.is_file() {
            return Err(PortError::invalid_input(format!(
                "path '{rel_path}' is not a regular file"
            )));
        }
        let canon = fs::canonicalize(&abs)
            .map_err(|err| io_err(format!("failed canonicalizing '{rel_path}': {err}")))?;
        if !canon.starts_with(self.root()) {
            return Err(PortError::policy_denied(
                "resolved file path escapes workspace root allowlist",
            ));
        }

        let cap = max_bytes.clamp(1, MAX_IAC_FILE_BYTES);
        if meta.len() > cap as u64 {
            return Err(size_err(rel_path, cap));
        }
        let file = File::open(&canon)
            .map_err(|err| io_err(format!("failed opening '{rel_path}': {err}")))?;
        let mut buf = Vec::new();
        file.take((cap + 1) as u64)
            .read_to_end(&mut buf)
            .map_err(|err| io_err(format!("failed reading '{rel_path}': {err}")))?;
        if buf.len() > cap {
            return Err(size_err(rel_path, cap));
        }
        let text = String::from_utf8(buf).map_err(|_| {
            PortError::invalid_input(format!("IaC file '{rel_path}' is not valid UTF-8"))
        })?;
        Ok(Redactor::new().redact_text(&text).0)
    }

    fn write_bounded_iac_file(&self, rel_path: &str, content: &str) -> Result<(), PortError> {
        self.write_iac_files_atomic(&[(rel_path.to_string(), content.to_string())])
    }

    fn write_iac_files_atomic(&self, files: &[(String, String)]) -> Result<(), PortError> {
        if files.is_empty() {
            return Err(PortError::invalid_input(
                "no workspace IaC files supplied for write",
            ));
        }
        let mut validated: Vec<StagedIacWrite> = Vec::with_capacity(files.len());
        for (rel_path, content) in files {
            if content.len() > MAX_IAC_FILE_BYTES {
                return Err(size_err(rel_path, MAX_IAC_FILE_BYTES));
            }
            let (clean_rel, _) = validate_iac_rel_path(rel_path)?;
            let abs = self
                .resolve_safe_path(&clean_rel)
                .map_err(PortError::from)?;
            let backup =
                match fs::symlink_metadata(&abs) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            return Err(PortError::policy_denied(format!(
                                "symlink target rejected at '{rel_path}'"
                            )));
                        }
                        if !meta.is_file() {
                            return Err(PortError::invalid_input(format!(
                                "target '{rel_path}' exists and is not a regular file"
                            )));
                        }
                        Some(fs::read(&abs).map_err(|err| {
                            io_err(format!("failed backing up '{rel_path}': {err}"))
                        })?)
                    }
                    Err(_) => None,
                };
            validated.push(StagedIacWrite {
                clean_rel,
                abs,
                backup,
                bytes: content.as_bytes().to_vec(),
            });
        }

        let mut written_indices: Vec<usize> = Vec::new();
        for (idx, item) in validated.iter().enumerate() {
            if let Err(err) = self.write_bytes_atomic(&item.clean_rel, &item.bytes) {
                for prev_idx in written_indices.into_iter().rev() {
                    if let Some(prev) = validated.get(prev_idx) {
                        match &prev.backup {
                            Some(old_bytes) => {
                                let _ = self.write_bytes_atomic(&prev.clean_rel, old_bytes);
                            }
                            None => {
                                let _ = fs::remove_file(&prev.abs);
                            }
                        }
                    }
                }
                return Err(PortError::from(err));
            }
            written_indices.push(idx);
        }
        Ok(())
    }
}
