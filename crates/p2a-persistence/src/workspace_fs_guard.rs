//! Shared symlink/NTFS-reparse path containment guards, bounded regular-file reads,
//! and atomic staging helpers for workspace persistence adapters (`AGENTS.md` §15.5 & §16.0).

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use p2a_ports::{port_error_codes, EntropySourcePort, PortError, PortErrorCategory};

use crate::error::{persistence_error_codes, PersistenceError};

static ATOMIC_STAGING_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) enum WalkOutcome {
    Missing,
    NotRegularFile,
    RegularFile(PathBuf),
}

pub(crate) fn io_port_err(msg: impl Into<String>) -> PortError {
    PortError::from(PersistenceError::coded(
        persistence_error_codes::IO_FAILED,
        msg,
    ))
}

pub(crate) fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        meta.file_type().is_symlink()
            || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub(crate) fn generate_staging_tag(
    entropy: &dyn EntropySourcePort,
) -> Result<String, PersistenceError> {
    let pid = std::process::id();
    let seq = ATOMIC_STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut nonce = [0u8; 8];
    entropy.fill_bytes(&mut nonce).map_err(|err| {
        PersistenceError::coded(
            persistence_error_codes::CSPRNG_UNAVAILABLE,
            format!("entropy source failed while generating atomic staging nonce: {err}"),
        )
    })?;
    Ok(format!("{pid}.{seq}.{}", hex::encode(nonce)))
}

pub(crate) fn inspect_non_symlink_root(root: &Path) -> Result<Option<PathBuf>, PortError> {
    let meta = match fs::symlink_metadata(root) {
        Ok(m) => m,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(io_port_err(format!(
                "failed inspecting workspace root '{}': {err}",
                root.display()
            )));
        }
    };
    if is_reparse_or_symlink(&meta) || !meta.is_dir() {
        return Err(PortError::policy_denied(
            "workspace root must be a regular non-symlink directory",
        ));
    }
    let canon = fs::canonicalize(root).map_err(|err| {
        io_port_err(format!(
            "failed canonicalizing workspace root '{}': {err}",
            root.display()
        ))
    })?;
    Ok(Some(canon))
}

pub(crate) fn normalize_workspace_rel_segments(rel_path: &str) -> Result<Vec<String>, PortError> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty()
        || trimmed.starts_with(['/', '\\'])
        || trimmed.contains(':')
        || trimmed.chars().any(char::is_control)
    {
        return Err(PortError::policy_denied(
            "workspace path must be relative, non-empty, and free of drive prefixes or control characters",
        ));
    }
    let mut segs = Vec::new();
    for raw in trimmed.split(['/', '\\']) {
        if raw.is_empty() || raw == "." {
            continue;
        }
        if raw == ".." {
            return Err(PortError::policy_denied(format!(
                "path traversal ('..') rejected in workspace path '{rel_path}'"
            )));
        }
        segs.push(raw.to_string());
    }
    if segs.is_empty() {
        return Err(PortError::policy_denied(
            "workspace path must contain a filename component",
        ));
    }
    Ok(segs)
}

pub(crate) fn walk_existing_file_no_symlink(
    canon_root: &Path,
    segs: &[String],
    rel_label: &str,
) -> Result<WalkOutcome, PortError> {
    let Some((file_seg, dir_segs)) = segs.split_last() else {
        return Err(PortError::invalid_input("empty workspace relative path"));
    };

    let mut cursor = canon_root.to_path_buf();
    for seg in dir_segs {
        cursor.push(seg);
        let meta = match fs::symlink_metadata(&cursor) {
            Ok(m) => m,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(WalkOutcome::Missing),
            Err(err) => {
                return Err(io_port_err(format!(
                    "failed checking workspace directory '{seg}' for '{rel_label}': {err}"
                )));
            }
        };
        if is_reparse_or_symlink(&meta) {
            return Err(PortError::policy_denied(format!(
                "symlink/reparse traversal rejected at '{seg}' for '{rel_label}'"
            )));
        }
        if !meta.is_dir() {
            return Err(PortError::policy_denied(format!(
                "intermediate path component '{seg}' is not a directory for '{rel_label}'"
            )));
        }
    }

    cursor.push(file_seg);
    let final_meta = match fs::symlink_metadata(&cursor) {
        Ok(m) => m,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(WalkOutcome::Missing),
        Err(err) => {
            return Err(io_port_err(format!(
                "failed inspecting workspace file '{rel_label}': {err}"
            )));
        }
    };
    if is_reparse_or_symlink(&final_meta) {
        return Err(PortError::policy_denied(format!(
            "symlink/reparse target rejected for '{rel_label}'"
        )));
    }
    if !final_meta.is_file() {
        return Ok(WalkOutcome::NotRegularFile);
    }

    let canon_target = fs::canonicalize(&cursor)
        .map_err(|err| io_port_err(format!("failed canonicalizing '{rel_label}': {err}")))?;
    if !canon_target.starts_with(canon_root) {
        return Err(PortError::policy_denied(format!(
            "resolved path '{rel_label}' escapes workspace root allowlist"
        )));
    }
    Ok(WalkOutcome::RegularFile(canon_target))
}

pub(crate) fn walk_create_parent_no_symlink(
    canon_root: &Path,
    dir_segs: &[String],
    rel_label: &str,
) -> Result<PathBuf, PortError> {
    let mut cursor = canon_root.to_path_buf();
    for seg in dir_segs {
        cursor.push(seg);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if is_reparse_or_symlink(&meta) || !meta.is_dir() {
                    return Err(PortError::policy_denied(format!(
                        "directory component '{seg}' for '{rel_label}' must be a regular non-symlink directory"
                    )));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                fs::create_dir(&cursor).map_err(|e| {
                    io_port_err(format!(
                        "failed creating directory '{seg}' for '{rel_label}': {e}"
                    ))
                })?;
                let meta = fs::symlink_metadata(&cursor).map_err(|e| {
                    io_port_err(format!("failed verifying created directory '{seg}': {e}"))
                })?;
                if is_reparse_or_symlink(&meta) || !meta.is_dir() {
                    return Err(PortError::policy_denied(format!(
                        "created directory '{seg}' for '{rel_label}' is invalid"
                    )));
                }
            }
            Err(err) => {
                return Err(io_port_err(format!(
                    "failed inspecting directory '{seg}' for '{rel_label}': {err}"
                )));
            }
        }
    }
    let canon_parent = fs::canonicalize(&cursor).map_err(|err| {
        io_port_err(format!(
            "failed canonicalizing parent dir for '{rel_label}': {err}"
        ))
    })?;
    if !canon_parent.starts_with(canon_root) {
        return Err(PortError::policy_denied(format!(
            "parent directory for '{rel_label}' escapes workspace root"
        )));
    }
    Ok(canon_parent)
}

pub(crate) fn read_bounded_regular_utf8(
    canon_path: &Path,
    max_bytes: usize,
    rel_label: &str,
) -> Result<String, PortError> {
    let cap = max_bytes.max(1);
    let file = File::open(canon_path)
        .map_err(|err| io_port_err(format!("failed opening '{rel_label}': {err}")))?;
    let handle_meta = file
        .metadata()
        .map_err(|err| io_port_err(format!("failed inspecting handle for '{rel_label}': {err}")))?;
    if is_reparse_or_symlink(&handle_meta) || !handle_meta.is_file() {
        return Err(PortError::policy_denied(format!(
            "handle for '{rel_label}' is not a regular non-symlink file"
        )));
    }
    if handle_meta.len() > cap as u64 {
        return Err(PortError::new(
            port_error_codes::SIZE_LIMIT,
            PortErrorCategory::SizeLimit,
            format!("file '{rel_label}' exceeds {cap} byte limit"),
            false,
        ));
    }
    let mut buf = Vec::new();
    file.take((cap + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|err| io_port_err(format!("failed reading '{rel_label}': {err}")))?;
    if buf.len() > cap {
        return Err(PortError::new(
            port_error_codes::SIZE_LIMIT,
            PortErrorCategory::SizeLimit,
            format!("file '{rel_label}' exceeds {cap} byte limit"),
            false,
        ));
    }
    String::from_utf8(buf).map_err(|_| {
        PortError::invalid_input(format!("workspace file '{rel_label}' is not valid UTF-8"))
    })
}

pub(crate) fn write_file_bytes_atomic(
    abs_target: &Path,
    bytes: &[u8],
    entropy: &dyn EntropySourcePort,
) -> Result<(), PortError> {
    let fname = abs_target
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("p2a-file");
    let tag = generate_staging_tag(entropy).map_err(PortError::from)?;
    let tmp = abs_target.with_file_name(format!(".{fname}.{tag}.p2a-tmp"));
    let bak = abs_target.with_file_name(format!(".{fname}.{tag}.p2a-bak"));

    {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|err| io_port_err(format!("failed staging atomic write: {err}")))?;
        file.write_all(bytes).map_err(|err| {
            let _ = fs::remove_file(&tmp);
            io_port_err(format!("failed writing staged bytes: {err}"))
        })?;
        file.sync_all().map_err(|err| {
            let _ = fs::remove_file(&tmp);
            io_port_err(format!("failed fsyncing staged write: {err}"))
        })?;
    }

    let had_existing = match fs::symlink_metadata(abs_target) {
        Ok(meta) => {
            if is_reparse_or_symlink(&meta) || !meta.is_file() {
                let _ = fs::remove_file(&tmp);
                return Err(PortError::policy_denied(format!(
                    "target '{}' must be a regular non-symlink file",
                    abs_target.display()
                )));
            }
            true
        }
        Err(err) if err.kind() == ErrorKind::NotFound => false,
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            return Err(io_port_err(format!(
                "failed inspecting target '{}' before swap: {err}",
                abs_target.display()
            )));
        }
    };

    if had_existing {
        let _ = fs::remove_file(&bak);
        if let Err(err) = fs::rename(abs_target, &bak) {
            let _ = fs::remove_file(&tmp);
            return Err(io_port_err(format!(
                "failed backing up target before atomic swap: {err}"
            )));
        }
    }

    if let Err(err) = fs::rename(&tmp, abs_target) {
        if had_existing {
            let _ = fs::rename(&bak, abs_target);
        }
        let _ = fs::remove_file(&tmp);
        return Err(io_port_err(format!(
            "failed finalizing atomic rename: {err}"
        )));
    }

    if had_existing {
        let _ = fs::remove_file(&bak);
    }
    Ok(())
}
