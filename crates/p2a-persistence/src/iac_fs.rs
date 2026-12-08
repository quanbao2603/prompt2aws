//! Workspace-bounded IaC file port implementation (`WL-5` / 5C, `AGENTS.md` §15.5).
//!
//! Enforces strict root containment, symlinks/junction rejection, allowlisted extensions
//! (`.tf/.tfvars/.json/.yaml/.yml`), `MAX_IAC_FILE_BYTES = 512 KiB`, `MAX_IAC_LIST_FILES = 200`,
//! `MAX_IAC_DIR_DEPTH = 6`, atomic multi-file rollback, and `Redactor` secret scrubbing.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};

use p2a_ports::{
    port_error_codes, PortError, PortErrorCategory, WorkspaceIacFileEntry, WorkspaceIacFilePort,
    MAX_IAC_DIR_DEPTH, MAX_IAC_FILE_BYTES, MAX_IAC_LIST_FILES,
};
use p2a_security::Redactor;
use sha2::{Digest, Sha256};

use crate::error::{persistence_error_codes, PersistenceError};
use crate::iac_fs_path::{format_rel_forward, is_allowlisted_ext, validate_iac_rel_path};
use crate::project_fs::{unique_staging_tag, WorkspaceProjectStore};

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

struct PriorTargetState {
    bytes: Vec<u8>,
    sha256: [u8; 32],
}

struct StagedIacWrite {
    rel_path: String,
    abs: PathBuf,
    tmp: PathBuf,
    bak: PathBuf,
    prior: Option<PriorTargetState>,
    bytes: Vec<u8>,
}

fn sha256_raw(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

fn verify_prior_unchanged(abs: &Path, prior: Option<&PriorTargetState>) -> Result<(), PortError> {
    match (fs::symlink_metadata(abs), prior) {
        (Ok(meta), Some(expected)) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(PortError::conflict(format!(
                    "target '{}' type changed during atomic staging",
                    abs.display()
                )));
            }
            let current = fs::read(abs)
                .map_err(|err| io_err(format!("failed verifying prior target: {err}")))?;
            if sha256_raw(&current) != expected.sha256 {
                return Err(PortError::conflict(format!(
                    "target '{}' changed concurrently during atomic staging",
                    abs.display()
                )));
            }
            Ok(())
        }
        (Err(e), None) if e.kind() == ErrorKind::NotFound => Ok(()),
        (Ok(_), None) => Err(PortError::conflict(format!(
            "target '{}' appeared concurrently during atomic staging",
            abs.display()
        ))),
        (Err(e), Some(_)) if e.kind() == ErrorKind::NotFound => Err(PortError::conflict(format!(
            "target '{}' disappeared concurrently during atomic staging",
            abs.display()
        ))),
        (Err(e), _) => Err(io_err(format!("failed checking prior target: {e}"))),
    }
}

fn rollback_promoted_targets(staged: &[StagedIacWrite], promoted_indices: &[usize]) {
    for &idx in promoted_indices.iter().rev() {
        if let Some(item) = staged.get(idx) {
            match &item.prior {
                Some(old) => {
                    if fs::rename(&item.bak, &item.abs).is_err() {
                        let _ = fs::write(&item.abs, &old.bytes);
                    }
                }
                None => {
                    let _ = fs::remove_file(&item.abs);
                }
            }
            let _ = fs::remove_file(&item.bak);
        }
    }
    for item in staged {
        let _ = fs::remove_file(&item.tmp);
    }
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
        let mut seen_paths = BTreeSet::new();
        let mut staged: Vec<StagedIacWrite> = Vec::with_capacity(files.len());
        for (rel_path, content) in files {
            if content.len() > MAX_IAC_FILE_BYTES {
                return Err(size_err(rel_path, MAX_IAC_FILE_BYTES));
            }
            let (clean_rel, _) = validate_iac_rel_path(rel_path)?;
            if !seen_paths.insert(clean_rel.clone()) {
                return Err(PortError::invalid_input(format!(
                    "duplicate target path '{rel_path}' in atomic IaC write"
                )));
            }
            let abs = self
                .resolve_safe_path(&clean_rel)
                .map_err(PortError::from)?;
            let prior = match fs::symlink_metadata(&abs) {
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
                    let old_bytes = fs::read(&abs)
                        .map_err(|err| io_err(format!("failed backing up '{rel_path}': {err}")))?;
                    let sha256 = sha256_raw(&old_bytes);
                    Some(PriorTargetState {
                        bytes: old_bytes,
                        sha256,
                    })
                }
                Err(err) if err.kind() == ErrorKind::NotFound => None,
                Err(err) => {
                    return Err(io_err(format!(
                        "failed inspecting target '{rel_path}': {err}"
                    )));
                }
            };
            let fname = abs
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("p2a-iac");
            let tag = unique_staging_tag().map_err(PortError::from)?;
            let tmp = abs.with_file_name(format!(".{fname}.{tag}.p2a-tmp"));
            let bak = abs.with_file_name(format!(".{fname}.{tag}.p2a-bak"));
            staged.push(StagedIacWrite {
                rel_path: rel_path.clone(),
                abs,
                tmp,
                bak,
                prior,
                bytes: content.as_bytes().to_vec(),
            });
        }

        // Phase 1: create parent directories, write, and fsync ALL temp files before modifying
        // any live target file on disk.
        let mut created_tmps: Vec<PathBuf> = Vec::with_capacity(staged.len());
        for item in &staged {
            if let Some(parent) = item.abs.parent() {
                if let Err(err) = fs::create_dir_all(parent) {
                    for tmp in &created_tmps {
                        let _ = fs::remove_file(tmp);
                    }
                    return Err(io_err(format!(
                        "failed creating parent directory for '{}': {err}",
                        item.rel_path
                    )));
                }
            }
            let write_res = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&item.tmp)
                .and_then(|mut file| {
                    file.write_all(&item.bytes)?;
                    file.sync_all()
                });
            if let Err(err) = write_res {
                let _ = fs::remove_file(&item.tmp);
                for tmp in &created_tmps {
                    let _ = fs::remove_file(tmp);
                }
                return Err(io_err(format!(
                    "failed staging atomic IaC write '{}': {err}",
                    item.rel_path
                )));
            }
            created_tmps.push(item.tmp.clone());
        }

        // Verify prior_manifest digests before promoting any staged file.
        for item in &staged {
            if let Err(err) = verify_prior_unchanged(&item.abs, item.prior.as_ref()) {
                for tmp in &created_tmps {
                    let _ = fs::remove_file(tmp);
                }
                return Err(err);
            }
        }

        // Phase 2: promote all synced temp files with full rollback on any failure.
        let mut promoted_indices: Vec<usize> = Vec::with_capacity(staged.len());
        for (idx, item) in staged.iter().enumerate() {
            if item.prior.is_some() {
                let _ = fs::remove_file(&item.bak);
                if let Err(err) = fs::rename(&item.abs, &item.bak) {
                    rollback_promoted_targets(&staged, &promoted_indices);
                    return Err(io_err(format!(
                        "failed backing up '{}' before atomic promote: {err}",
                        item.rel_path
                    )));
                }
            }
            if let Err(err) = fs::rename(&item.tmp, &item.abs) {
                if item.prior.is_some() {
                    let _ = fs::rename(&item.bak, &item.abs);
                    let _ = fs::remove_file(&item.bak);
                }
                rollback_promoted_targets(&staged, &promoted_indices);
                return Err(io_err(format!(
                    "failed promoting staged IaC file '{}': {err}",
                    item.rel_path
                )));
            }
            promoted_indices.push(idx);
        }

        for item in &staged {
            if item.prior.is_some() {
                let _ = fs::remove_file(&item.bak);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_promoted_targets_restores_backup_and_removes_new_files() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("p2a_iac_rollback_{nanos}"));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::create_dir_all(&root);

        let existing_abs = root.join("main.tf");
        let existing_bak = root.join(".main.tf.bak");
        let existing_tmp = root.join(".main.tf.tmp");
        let new_abs = root.join("outputs.tf");
        let new_tmp = root.join(".outputs.tf.tmp");

        let old_bytes = b"old = true\n".to_vec();
        let _ = fs::write(&existing_bak, &old_bytes);
        let _ = fs::write(&existing_abs, b"new = true\n");
        let _ = fs::write(&new_abs, b"output \"x\" {}\n");
        let _ = fs::write(&new_tmp, b"temp");

        let staged = vec![
            StagedIacWrite {
                rel_path: "main.tf".to_string(),
                abs: existing_abs.clone(),
                tmp: existing_tmp,
                bak: existing_bak.clone(),
                prior: Some(PriorTargetState {
                    sha256: sha256_raw(&old_bytes),
                    bytes: old_bytes,
                }),
                bytes: b"new = true\n".to_vec(),
            },
            StagedIacWrite {
                rel_path: "outputs.tf".to_string(),
                abs: new_abs.clone(),
                tmp: new_tmp.clone(),
                bak: root.join(".outputs.tf.bak"),
                prior: None,
                bytes: b"output \"x\" {}\n".to_vec(),
            },
        ];

        rollback_promoted_targets(&staged, &[0, 1]);

        assert_eq!(
            fs::read(&existing_abs).ok().as_deref(),
            Some(b"old = true\n".as_slice())
        );
        assert!(!new_abs.exists());
        assert!(!existing_bak.exists());
        assert!(!new_tmp.exists());

        let _ = fs::remove_dir_all(&root);
    }
}
