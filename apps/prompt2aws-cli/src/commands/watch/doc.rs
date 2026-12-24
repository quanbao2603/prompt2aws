//! Read-only DB WAL watermark polling `--watch` loop for `render --doc` and `validate --doc` (`C-P1-4`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_application::{redact_chat_text, WorkspaceWatchPollOutcome, WorkspaceWatchPollState};
use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use p2a_schema::{fingerprint_full, ArchitectureDocument};
use tokio::sync::Notify;

use super::watch_core::{MAX_WATCH_INTERVAL_MS, MIN_WATCH_INTERVAL_MS};
use crate::commands::formatting::format_utc_iso;
use crate::commands::input::InputTarget;
use crate::commands::output::load_document_with_global;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliWorkspaceReadAccess as _};

pub fn run_doc_watch_with_ctrl_c<F>(
    doc_id: &str,
    global: &GlobalCliArgs,
    interval_ms: u64,
    is_validate_mode: bool,
    suppress_stderr_text: bool,
    tokio_rt: &tokio::runtime::Runtime,
    mut on_doc: F,
) -> Result<(), CliFailure>
where
    F: FnMut(&ArchitectureDocument) -> Result<(), CliFailure>,
{
    let cancel = Arc::new(AtomicCancelFlag::new());
    let cancel_notify = Arc::new(Notify::new());
    tokio_rt.block_on(async {
        let sig_cancel = Arc::clone(&cancel);
        let loop_notify = Arc::clone(&cancel_notify);
        let sig_task = tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                sig_cancel.cancel();
                loop_notify.notify_waiters();
            }
        });

        let ro = composition_builders::build_read_only_runtime(global)?;
        let initial_doc = load_document_with_global(InputTarget::Doc(doc_id), global)?;
        let mut last_rev = initial_doc.document_revision;
        let mut last_fp = fingerprint_full(&initial_doc).unwrap_or_default();
        let watch_svc = ro.workspace_read_services().watch_service();
        let mut watch_state = WorkspaceWatchPollState::default();
        if let Some(ref svc) = watch_svc {
            let _ = svc.step_watch(&mut watch_state, unix_now_secs(), 0);
        }

        let t0 = Instant::now();
        if let Err(err) = on_doc(&initial_doc) {
            if !suppress_stderr_text {
                let label = if is_validate_mode {
                    "[watch] validation/parse error"
                } else {
                    "[watch] validation/parse error (previous output preserved)"
                };
                eprintln!("{label}: {}", redact_chat_text(&err.message));
            }
        } else if !suppress_stderr_text {
            eprintln!(
                "[watch {}] watching --doc '{}' rev={} (interval={}ms, {}ms)",
                format_utc_iso(unix_now_secs()),
                doc_id,
                last_rev,
                interval_ms,
                t0.elapsed().as_millis()
            );
        }

        let period = Duration::from_millis(interval_ms.clamp(MIN_WATCH_INTERVAL_MS, MAX_WATCH_INTERVAL_MS));
        let mut ticker = tokio::time::interval(period);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ticker.tick().await;

        let res = loop {
            if cancel.is_cancelled() {
                break Err(CliFailure::cancelled("[watch] stopped by signal"));
            }
            tokio::select! {
                biased;
                () = cancel_notify.notified() => break Err(CliFailure::cancelled("[watch] stopped by signal")),
                _ = ticker.tick() => {}
            }
            if cancel.is_cancelled() {
                break Err(CliFailure::cancelled("[watch] stopped by signal"));
            }
            if let Some(ref svc) = watch_svc {
                match svc.step_watch(&mut watch_state, unix_now_secs(), 0) {
                    Ok(WorkspaceWatchPollOutcome::Unchanged { .. })
                    | Ok(WorkspaceWatchPollOutcome::Debouncing { .. }) => continue,
                    Ok(WorkspaceWatchPollOutcome::Initialized { .. })
                    | Ok(WorkspaceWatchPollOutcome::Changed { .. })
                    | Err(_) => {}
                }
            }
            match load_document_with_global(InputTarget::Doc(doc_id), global) {
                Ok(doc) => {
                    let fp = fingerprint_full(&doc).unwrap_or_default();
                    if doc.document_revision != last_rev || fp != last_fp {
                        last_rev = doc.document_revision;
                        last_fp = fp;
                        let cyc = Instant::now();
                        if let Err(err) = on_doc(&doc) {
                            if !suppress_stderr_text {
                                let label = if is_validate_mode {
                                    "[watch] validation/parse error"
                                } else {
                                    "[watch] validation/parse error (previous output preserved)"
                                };
                                eprintln!("{label}: {}", redact_chat_text(&err.message));
                            }
                        } else if !suppress_stderr_text {
                            eprintln!(
                                "[watch {}] updated --doc '{}' rev={} ({}ms)",
                                format_utc_iso(unix_now_secs()),
                                doc_id,
                                last_rev,
                                cyc.elapsed().as_millis()
                            );
                        }
                    }
                }
                Err(err) => {
                    if !suppress_stderr_text {
                        eprintln!(
                            "[watch] read error (waiting for next revision): {}",
                            redact_chat_text(&err.message)
                        );
                    }
                }
            }
        };
        sig_task.abort();
        res
    })
}
