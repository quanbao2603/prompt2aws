//! Bounded offline event-driven `--watch` loop (`notify` + fallback poll) for `render` and `validate` (`C2-2`, `P2-3`).
//!
//! Uses `notify::RecommendedWatcher` OS filesystem events (with bounded interval fallback),
//! symlink/reparse checks on every cycle, short Windows lock retry (`50ms x 3`), and
//! cooperative `Ctrl+C` / cancellation exit code `130`.

use std::fs::{self, File};
use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use notify::{RecursiveMode, Watcher as _};
use p2a_application::redact_chat_text;
use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, Notify};

use crate::commands::format_utils::format_utc_iso;
use crate::commands::input::{
    current_dir_canonical, is_reparse_or_symlink, resolve_and_check_no_reparse, MAX_DOC_INPUT_BYTES,
};
pub use crate::commands::watch_doc::run_doc_watch_with_ctrl_c;
use crate::commands::{unix_now_secs, CliFailure};

pub const DEFAULT_WATCH_INTERVAL_MS: u64 = 300;
pub const MIN_WATCH_INTERVAL_MS: u64 = 200;
pub const MAX_WATCH_INTERVAL_MS: u64 = 5000;
pub const DEFAULT_WATCH_DEBOUNCE_MS: u64 = 150;
pub const MIN_WATCH_DEBOUNCE_MS: u64 = 50;
pub const MAX_WATCH_DEBOUNCE_MS: u64 = 2000;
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

fn watch_error_label(is_validate_mode: bool) -> &'static str {
    if is_validate_mode {
        "[watch] validation/parse error"
    } else {
        "[watch] validation/parse error (previous output preserved)"
    }
}

#[derive(Debug, Clone, Copy)]
pub struct WatchLoopOptions<'a> {
    pub path: &'a Path,
    pub interval_ms: u64,
    pub debounce_ms: u64,
    pub is_validate_mode: bool,
    pub suppress_stderr_text: bool,
}

/// Runs the watch loop driven by a `tokio::runtime::Runtime` and `Ctrl+C` signal handler.
pub fn run_watch_with_ctrl_c<F>(
    opts: WatchLoopOptions<'_>,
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
        let res =
            run_watch_loop_cancellable_with_opts(opts, cancel, cancel_notify, on_change).await;
        sig_task.abort();
        drop(sig_notify);
        res
    })
}

/// Async watch polling loop parameterized with an `AtomicCancelFlag` + `Notify` hook for tests.
#[cfg(test)]
pub async fn run_watch_loop_cancellable<F>(
    path: &Path,
    interval_ms: u64,
    suppress_stderr_text: bool,
    cancel: Arc<AtomicCancelFlag>,
    cancel_notify: Arc<Notify>,
    on_change: F,
) -> Result<(), CliFailure>
where
    F: FnMut(&[u8]) -> Result<(), CliFailure>,
{
    run_watch_loop_cancellable_with_opts(
        WatchLoopOptions {
            path,
            interval_ms,
            debounce_ms: 0,
            is_validate_mode: false,
            suppress_stderr_text,
        },
        cancel,
        cancel_notify,
        on_change,
    )
    .await
}

pub async fn run_watch_loop_cancellable_with_opts<F>(
    opts: WatchLoopOptions<'_>,
    cancel: Arc<AtomicCancelFlag>,
    cancel_notify: Arc<Notify>,
    mut on_change: F,
) -> Result<(), CliFailure>
where
    F: FnMut(&[u8]) -> Result<(), CliFailure>,
{
    let cwd = current_dir_canonical()?;
    let (mut last_fp, initial_bytes) = read_watched_with_retry(opts.path, &cwd).await?;
    let mut last_change = Instant::now();
    let t0 = Instant::now();
    if let Err(err) = on_change(&initial_bytes) {
        if !opts.suppress_stderr_text {
            eprintln!(
                "{}: {}",
                watch_error_label(opts.is_validate_mode),
                redact_chat_text(&err.message)
            );
        }
    } else if !opts.suppress_stderr_text {
        eprintln!(
            "[watch {}] watching '{}' (interval={}ms, {}ms)",
            format_utc_iso(unix_now_secs()),
            opts.path.display(),
            opts.interval_ms,
            t0.elapsed().as_millis()
        );
    }

    let parent_watch = resolve_and_check_no_reparse(opts.path, &cwd)
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let mut watcher_state = parent_watch
        .as_deref()
        .and_then(|dir| spawn_fs_notify_channel(dir, false));

    let fallback_ms = if watcher_state.is_some() {
        opts.interval_ms
            .clamp(MIN_WATCH_INTERVAL_MS, MAX_WATCH_INTERVAL_MS)
            .max(1000)
    } else {
        opts.interval_ms
            .clamp(MIN_WATCH_INTERVAL_MS, MAX_WATCH_INTERVAL_MS)
    };
    let mut ticker = tokio::time::interval(Duration::from_millis(fallback_ms));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ticker.tick().await;

    loop {
        if cancel.is_cancelled() {
            return Err(CliFailure::cancelled("[watch] stopped by signal"));
        }
        tokio::select! {
            biased;
            () = cancel_notify.notified() => return Err(CliFailure::cancelled("[watch] stopped by signal")),
            recv = async {
                match watcher_state.as_mut() {
                    Some((_, rx)) => rx.recv().await,
                    None => std::future::pending::<Option<()>>().await,
                }
            } => {
                if recv.is_none() {
                    watcher_state = None;
                }
            }
            _ = ticker.tick() => {}
        }
        if cancel.is_cancelled() {
            return Err(CliFailure::cancelled("[watch] stopped by signal"));
        }
        if quick_metadata_unchanged(opts.path, &cwd, &last_fp, last_change) == Some(true) {
            continue;
        }
        match read_watched_with_retry(opts.path, &cwd).await {
            Ok((mut fp, mut bytes)) if fp.sha256 != last_fp.sha256 => {
                if opts.debounce_ms > 0 {
                    let deb = Duration::from_millis(opts.debounce_ms.min(MAX_WATCH_DEBOUNCE_MS));
                    for _ in 0..4 {
                        tokio::select! {
                            biased;
                            () = cancel_notify.notified() => return Err(CliFailure::cancelled("[watch] stopped by signal")),
                            () = tokio::time::sleep(deb) => {}
                        }
                        if let Ok((next_fp, next_bytes)) =
                            read_watched_with_retry(opts.path, &cwd).await
                        {
                            if next_fp.sha256 == fp.sha256 {
                                break;
                            }
                            fp = next_fp;
                            bytes = next_bytes;
                        }
                    }
                }
                last_fp = fp;
                last_change = Instant::now();
                let cyc = Instant::now();
                if let Err(err) = on_change(&bytes) {
                    if !opts.suppress_stderr_text {
                        eprintln!(
                            "{}: {}",
                            watch_error_label(opts.is_validate_mode),
                            redact_chat_text(&err.message)
                        );
                    }
                } else if !opts.suppress_stderr_text {
                    eprintln!(
                        "[watch {}] updated '{}' ({}ms)",
                        format_utc_iso(unix_now_secs()),
                        opts.path.display(),
                        cyc.elapsed().as_millis()
                    );
                }
            }
            Ok(_) => {}
            Err(err) => {
                if !opts.suppress_stderr_text {
                    eprintln!(
                        "[watch] read error (waiting for next save): {}",
                        redact_chat_text(&err.message)
                    );
                }
            }
        }
    }
}

pub(super) fn spawn_fs_notify_channel(
    watch_root: &Path,
    recursive: bool,
) -> Option<(notify::RecommendedWatcher, mpsc::Receiver<()>)> {
    let (tx, rx) = mpsc::channel::<()>(32);
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if !matches!(ev.kind, notify::EventKind::Access(_)) {
                let _ = tx.try_send(());
            }
        }
    })
    .ok()?;
    let mode = if recursive {
        RecursiveMode::Recursive
    } else {
        RecursiveMode::NonRecursive
    };
    watcher.watch(watch_root, mode).ok()?;
    Some((watcher, rx))
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod tests;
