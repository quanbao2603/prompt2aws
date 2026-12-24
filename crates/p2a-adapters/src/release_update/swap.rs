//! Atomic binary staging, swap-with-backup (`.prev`), rollback, and stale staging cleanup (`v0.2.0`).
//!
//! On Windows, renaming a running executable (`prompt2aws-server.exe` -> `.prev`) is allowed by the OS,
//! enabling zero-downtime binary replacement while keeping a 1-click rollback backup.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use p2a_ports::{port_error_codes, PortError, PortErrorCategory};

use super::archive::allowlisted_binary_names;

static STAGE_SEQ: AtomicU64 = AtomicU64::new(0);
const STAGE_PREFIX: &str = ".p2a-update-stage-";
const PREV_SUFFIX: &str = ".prev";
const ROLLBACK_TMP_SUFFIX: &str = ".rollback-tmp";

fn io_err(action: &str, path: &Path, err: impl std::fmt::Display) -> PortError {
    PortError::new(
        port_error_codes::INTERNAL,
        PortErrorCategory::Internal,
        format!("{action} '{}': {err}", path.display()),
        false,
    )
}

/// Detects whether `install_dir` exists and is writable for self-update.
pub fn detect_can_self_update(install_dir: &Path) -> (bool, String) {
    if !install_dir.is_dir() {
        return (
            false,
            format!(
                "install directory '{}' does not exist or is not a directory",
                install_dir.display()
            ),
        );
    }
    let probe = install_dir.join(format!(".p2a-probe-{}", std::process::id()));
    match fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = fs::remove_file(&probe);
            (
                true,
                format!("Self-update ready at {}", install_dir.display()),
            )
        }
        Err(err) => (
            false,
            format!(
                "install directory '{}' is not writable: {err}",
                install_dir.display()
            ),
        ),
    }
}

/// Checks whether at least one `prompt2aws*.prev` rollback backup exists in `install_dir`.
pub fn has_rollback_backup(install_dir: &Path, bin_ext: &str) -> bool {
    if !install_dir.is_dir() {
        return false;
    }
    allowlisted_binary_names(bin_ext).into_iter().any(|name| {
        let prev = install_dir.join(format!("{name}{PREV_SUFFIX}"));
        prev.is_file()
    })
}

/// Removes abandoned `.p2a-update-stage-*` staging directories without touching `*.prev` backups.
pub fn cleanup_stale_staging_dirs(install_dir: &Path) {
    let Ok(entries) = fs::read_dir(install_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.starts_with(STAGE_PREFIX) && entry.path().is_dir() {
            let _ = fs::remove_dir_all(entry.path());
        } else if name_str.ends_with(ROLLBACK_TMP_SUFFIX) && entry.path().is_file() {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Writes extracted binaries into a private staging dir, then atomically swaps each existing
/// binary to `<name>.prev` and installs the new binary. Any mid-swap error automatically rolls
/// back every touched binary so the install directory is never left half-upgraded.
pub fn stage_and_swap_binaries(
    install_dir: &Path,
    binaries: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<String>, PortError> {
    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let stage_dir: PathBuf =
        install_dir.join(format!("{STAGE_PREFIX}{}-{seq}", std::process::id()));
    if let Err(err) = fs::create_dir_all(&stage_dir) {
        return Err(io_err("failed creating staging directory", &stage_dir, err));
    }

    let mut staged_paths: Vec<(String, PathBuf)> = Vec::new();
    for (name, bytes) in binaries {
        let staged = stage_dir.join(name);
        if let Err(err) = fs::write(&staged, bytes) {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(io_err("failed writing staged binary", &staged, err));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&staged, fs::Permissions::from_mode(0o755));
        }
        staged_paths.push((name.clone(), staged));
    }

    let mut swapped: Vec<(String, bool)> = Vec::new();
    for (name, staged) in &staged_paths {
        let dest = install_dir.join(name);
        let prev = install_dir.join(format!("{name}{PREV_SUFFIX}"));
        let had_existing = dest.exists();
        if had_existing {
            if prev.exists() {
                if let Err(err) = fs::remove_file(&prev) {
                    rollback_touched(install_dir, &swapped);
                    let _ = fs::remove_dir_all(&stage_dir);
                    return Err(io_err(
                        "failed removing previous rollback backup (close other running prompt2aws processes)",
                        &prev,
                        err,
                    ));
                }
            }
            if let Err(err) = fs::rename(&dest, &prev) {
                rollback_touched(install_dir, &swapped);
                let _ = fs::remove_dir_all(&stage_dir);
                return Err(io_err("failed backing up existing binary", &dest, err));
            }
        }
        if let Err(err) = fs::rename(staged, &dest) {
            if had_existing {
                let _ = fs::rename(&prev, &dest);
            }
            rollback_touched(install_dir, &swapped);
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(io_err("failed installing swapped binary", &dest, err));
        }
        swapped.push((name.clone(), had_existing));
    }

    let _ = fs::remove_dir_all(&stage_dir);
    Ok(swapped.into_iter().map(|(name, _)| name).collect())
}

fn rollback_touched(install_dir: &Path, swapped: &[(String, bool)]) {
    for (name, had_existing) in swapped.iter().rev() {
        let dest = install_dir.join(name);
        let prev = install_dir.join(format!("{name}{PREV_SUFFIX}"));
        if *had_existing {
            let _ = fs::remove_file(&dest);
            let _ = fs::rename(&prev, &dest);
        } else {
            let _ = fs::remove_file(&dest);
        }
    }
}

/// Restores `prompt2aws*.prev` backups back to their primary binary names atomically.
pub fn rollback_swapped_binaries(
    install_dir: &Path,
    bin_ext: &str,
) -> Result<Vec<String>, PortError> {
    let mut restorable: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    for name in allowlisted_binary_names(bin_ext) {
        let prev = install_dir.join(format!("{name}{PREV_SUFFIX}"));
        if prev.is_file() {
            restorable.push((name.clone(), install_dir.join(name), prev));
        }
    }
    if restorable.is_empty() {
        return Err(PortError::new(
            port_error_codes::NOT_FOUND,
            PortErrorCategory::NotFound,
            format!(
                "no previous version backups (*.prev) found in '{}'",
                install_dir.display()
            ),
            false,
        ));
    }

    let mut restored: Vec<String> = Vec::new();
    for (name, dest, prev) in restorable {
        let tmp_backup = install_dir.join(format!("{name}{ROLLBACK_TMP_SUFFIX}"));
        let had_dest = dest.exists();
        if had_dest {
            let _ = fs::remove_file(&tmp_backup);
            if let Err(err) = fs::rename(&dest, &tmp_backup) {
                return Err(io_err(
                    "failed staging current binary for rollback",
                    &dest,
                    err,
                ));
            }
        }
        if let Err(err) = fs::rename(&prev, &dest) {
            if had_dest {
                let _ = fs::rename(&tmp_backup, &dest);
            }
            return Err(io_err("failed restoring rollback binary", &prev, err));
        }
        let _ = fs::remove_file(&tmp_backup);
        restored.push(name);
    }
    Ok(restored)
}
