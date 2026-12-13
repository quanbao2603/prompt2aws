//! Bounded offline `--watch` polling loop for `render` and `validate` (`C2-2`).
//!
//! Uses pure `std::fs` metadata + SHA-256 + Tokio interval polling (NO `notify` crate),
//! symlink/reparse checks on every cycle, short Windows lock retry (`50ms x 3`), and
//! cooperative `Ctrl+C` / cancellation exit code `130`.

use std::fs::{self, File};
use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use p2a_application::redact_chat_text;
use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;

use crate::commands::input::{
    current_dir_canonical, is_reparse_or_symlink, resolve_and_check_no_reparse, MAX_DOC_INPUT_BYTES,
};
use crate::commands::CliFailure;

pub const DEFAULT_WATCH_INTERVAL_MS: u64 = 300;
pub const MIN_WATCH_INTERVAL_MS: u64 = 200;
pub const MAX_WATCH_INTERVAL_MS: u64 = 5000;
const LOCK_RETRY_ATTEMPTS: usize = 3;
const LOCK_RETRY_DELAY: Duration = Duration::from_millis(50);
const FAST_REHASH_WINDOW: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
struct WatchFingerprint {
    len: u64,
    modified: Option<SystemTime>,
    sha256: [u8; 32],
}

fn is_transient_io_err(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::PermissionDenied
            | std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::NotFound
            | std::io::ErrorKind::Interrupted
    ) || matches!(err.raw_os_error(), Some(32 | 33))
}

fn read_watched_once(
    path: &Path,
    cwd: &Path,
) -> Result<(WatchFingerprint, Vec<u8>), (bool, CliFailure)> {
    let resolved = resolve_and_check_no_reparse(path, cwd).map_err(|e| (false, e))?;
    let link_meta = fs::symlink_metadata(&resolved).map_err(|e| {
        (
            is_transient_io_err(&e),
            CliFailure::runtime(format!(
                "cannot access watched file '{}': {e}",
                path.display()
            )),
        )
    })?;
    if is_reparse_or_symlink(&link_meta) || !link_meta.is_file() {
        return Err((
            false,
            CliFailure::runtime(format!(
                "watched path '{}' must be a regular non-symlink file",
                path.display()
            )),
        ));
    }
    let file = File::open(&resolved).map_err(|e| {
        (
            is_transient_io_err(&e),
            CliFailure::runtime(format!(
                "failed opening watched file '{}': {e}",
                path.display()
            )),
        )
    })?;
    let handle_meta = file.metadata().map_err(|e| {
        (
            is_transient_io_err(&e),
            CliFailure::runtime(format!(
                "failed inspecting watched file '{}': {e}",
                path.display()
            )),
        )
    })?;
    if is_reparse_or_symlink(&handle_meta) || !handle_meta.is_file() {
        return Err((
            false,
            CliFailure::runtime(format!(
                "watched path '{}' handle is not a regular file",
                path.display()
            )),
        ));
    }
    if handle_meta.len() > MAX_DOC_INPUT_BYTES as u64 {
        return Err((
            false,
            CliFailure::runtime(format!(
                "watched file '{}' exceeds {MAX_DOC_INPUT_BYTES} byte limit",
                path.display()
            )),
        ));
    }
    let mut buf = Vec::new();
    file.take((MAX_DOC_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| {
            (
                is_transient_io_err(&e),
                CliFailure::runtime(format!(
                    "failed reading watched file '{}': {e}",
                    path.display()
                )),
            )
        })?;
    if buf.len() > MAX_DOC_INPUT_BYTES {
        return Err((
            false,
            CliFailure::runtime(format!(
                "watched file '{}' exceeds {MAX_DOC_INPUT_BYTES} byte limit",
                path.display()
            )),
        ));
    }
    let fp = WatchFingerprint {
        len: handle_meta.len(),
        modified: handle_meta.modified().ok(),
        sha256: Sha256::digest(&buf).into(),
    };
    Ok((fp, buf))
}

async fn read_watched_with_retry(
    path: &Path,
    cwd: &Path,
) -> Result<(WatchFingerprint, Vec<u8>), CliFailure> {
    for attempt in 0..=LOCK_RETRY_ATTEMPTS {
        match read_watched_once(path, cwd) {
            Ok(ok) => return Ok(ok),
            Err((true, _)) if attempt < LOCK_RETRY_ATTEMPTS => {
                tokio::time::sleep(LOCK_RETRY_DELAY).await;
            }
            Err((_, err)) => return Err(err),
        }
    }
    Err(CliFailure::runtime(format!(
        "failed reading watched file '{}' after lock retries",
        path.display()
    )))
}

fn quick_metadata_unchanged(
    path: &Path,
    cwd: &Path,
    prev: &WatchFingerprint,
    last_change: Instant,
) -> Option<bool> {
    if last_change.elapsed() < FAST_REHASH_WINDOW {
        return Some(false);
    }
    let resolved = resolve_and_check_no_reparse(path, cwd).ok()?;
    let meta = fs::symlink_metadata(&resolved).ok()?;
    if is_reparse_or_symlink(&meta) || !meta.is_file() {
        return None;
    }
    Some(meta.len() == prev.len && meta.modified().ok()? == prev.modified?)
}

/// Runs the watch loop driven by a `tokio::runtime::Runtime` and `Ctrl+C` signal handler.
pub fn run_watch_with_ctrl_c<F>(
    path: &Path,
    interval_ms: u64,
    suppress_stderr_text: bool,
    tokio_rt: &tokio::runtime::Runtime,
    on_change: F,
) -> Result<(), CliFailure>
where
    F: FnMut(&[u8]) -> Result<(), CliFailure>,
{
    let cancel = Arc::new(AtomicCancelFlag::new());
    let cancel_notify = Arc::new(Notify::new());
    tokio_rt.block_on(async {
        let sig_cancel = Arc::clone(&cancel);
        let sig_notify = Arc::new(Notify::new());
        let sig_notify_handle = Arc::clone(&sig_notify);
        let loop_notify = Arc::clone(&cancel_notify);
        let sig_task = tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                sig_cancel.cancel();
                sig_notify_handle.notify_waiters();
                loop_notify.notify_waiters();
            }
        });
        let res = run_watch_loop_cancellable(
            path,
            interval_ms,
            suppress_stderr_text,
            cancel,
            cancel_notify,
            on_change,
        )
        .await;
        sig_task.abort();
        drop(sig_notify);
        res
    })
}

/// Async watch polling loop parameterized with an `AtomicCancelFlag` + `Notify` hook for tests.
pub async fn run_watch_loop_cancellable<F>(
    path: &Path,
    interval_ms: u64,
    suppress_stderr_text: bool,
    cancel: Arc<AtomicCancelFlag>,
    cancel_notify: Arc<Notify>,
    mut on_change: F,
) -> Result<(), CliFailure>
where
    F: FnMut(&[u8]) -> Result<(), CliFailure>,
{
    let cwd = current_dir_canonical()?;
    let (mut last_fp, initial_bytes) = read_watched_with_retry(path, &cwd).await?;
    let mut last_change = Instant::now();
    if let Err(err) = on_change(&initial_bytes) {
        if !suppress_stderr_text {
            eprintln!(
                "[watch] validation/parse error (previous output preserved): {}",
                redact_chat_text(&err.message)
            );
        }
    } else if !suppress_stderr_text {
        eprintln!(
            "[watch] watching '{}' (interval={}ms)",
            path.display(),
            interval_ms
        );
    }

    let period =
        Duration::from_millis(interval_ms.clamp(MIN_WATCH_INTERVAL_MS, MAX_WATCH_INTERVAL_MS));
    let mut ticker = tokio::time::interval(period);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ticker.tick().await;

    loop {
        if cancel.is_cancelled() {
            return Err(CliFailure::cancelled("[watch] stopped by signal"));
        }
        tokio::select! {
            biased;
            () = cancel_notify.notified() => return Err(CliFailure::cancelled("[watch] stopped by signal")),
            _ = ticker.tick() => {}
        }
        if cancel.is_cancelled() {
            return Err(CliFailure::cancelled("[watch] stopped by signal"));
        }
        if quick_metadata_unchanged(path, &cwd, &last_fp, last_change) == Some(true) {
            continue;
        }
        match read_watched_with_retry(path, &cwd).await {
            Ok((fp, bytes)) if fp.sha256 != last_fp.sha256 => {
                last_fp = fp;
                last_change = Instant::now();
                if let Err(err) = on_change(&bytes) {
                    if !suppress_stderr_text {
                        eprintln!(
                            "[watch] validation/parse error (previous output preserved): {}",
                            redact_chat_text(&err.message)
                        );
                    }
                } else if !suppress_stderr_text {
                    eprintln!("[watch] updated '{}'", path.display());
                }
            }
            Ok(_) => {}
            Err(err) => {
                if !suppress_stderr_text {
                    eprintln!(
                        "[watch] read error (waiting for next save): {}",
                        redact_chat_text(&err.message)
                    );
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod tests;
