//! Incremental event-driven `validate --dir <DIR> --watch` using `notify` (`P2-3`).
//!
//! Tracks per-file SHA-256 digests across `.p2a.yaml` / `.p2a.json` workspace entries and
//! re-validates only modified or newly added files while enforcing symlink/bounded checks.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use p2a_application::redact_chat_text;
use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;

use crate::commands::format_utils::format_utc_iso;
use crate::commands::input::{parse_document_bytes, scan_p2a_raw_directory, MAX_DOC_INPUT_BYTES};
use crate::commands::validate_batch::validate_against_runtime;
use crate::commands::watch::{
    spawn_fs_notify_channel, MAX_WATCH_DEBOUNCE_MS, MAX_WATCH_INTERVAL_MS, MIN_WATCH_INTERVAL_MS,
};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntime, CliRuntimeOptions};

#[derive(Debug, Default)]
struct DirValidationState {
    hashes: BTreeMap<String, [u8; 32]>,
    valid: BTreeMap<String, bool>,
}

fn evaluate_dir_cycle(
    runtime: &CliRuntime,
    dir: &Path,
    strict_aws: bool,
    json: bool,
    suppress_stderr: bool,
    state: &mut DirValidationState,
    initial: bool,
) -> Result<(), CliFailure> {
    let raw_files = scan_p2a_raw_directory(dir, MAX_DOC_INPUT_BYTES)?;
    let mut next_hashes = BTreeMap::new();
    let mut next_valid = BTreeMap::new();

    for entry in raw_files {
        let rel = entry.rel_uri;
        match entry.bytes {
            Ok(bytes) => {
                let hash: [u8; 32] = Sha256::digest(&bytes).into();
                let changed = state.hashes.get(&rel) != Some(&hash);
                let ok = if !changed {
                    state.valid.get(&rel).copied().unwrap_or(true)
                } else {
                    let cyc = Instant::now();
                    let res = match parse_document_bytes(&bytes, Some(&entry.abs_path)) {
                        Ok(doc) => {
                            let report = validate_against_runtime(runtime, &doc, strict_aws);
                            let passed = !report.has_errors();
                            if json {
                                let line = serde_json::json!({
                                    "ok": passed,
                                    "path": rel,
                                    "error_count": report.errors().count(),
                                    "warning_count": report.warnings().count(),
                                    "elapsed_ms": cyc.elapsed().as_millis(),
                                    "timestamp": format_utc_iso(unix_now_secs()),
                                });
                                println!(
                                    "{}",
                                    serde_json::to_string(&line)
                                        .map_err(|e| CliFailure::runtime(e.to_string()))?
                                );
                            } else if !initial {
                                println!(
                                    "[watch {}] {} '{}' (errors={}, warnings={}, {}ms)",
                                    format_utc_iso(unix_now_secs()),
                                    if passed { "PASS" } else { "FAIL" },
                                    rel,
                                    report.errors().count(),
                                    report.warnings().count(),
                                    cyc.elapsed().as_millis(),
                                );
                            }
                            passed
                        }
                        Err(err) => {
                            if json {
                                let line = serde_json::json!({
                                    "ok": false,
                                    "path": rel,
                                    "error": redact_chat_text(&err.message),
                                    "timestamp": format_utc_iso(unix_now_secs()),
                                });
                                println!(
                                    "{}",
                                    serde_json::to_string(&line)
                                        .map_err(|e| CliFailure::runtime(e.to_string()))?
                                );
                            } else if !suppress_stderr {
                                eprintln!(
                                    "[watch] validation/parse error '{}': {}",
                                    rel,
                                    redact_chat_text(&err.message)
                                );
                            }
                            false
                        }
                    };
                    res
                };
                next_hashes.insert(rel.clone(), hash);
                next_valid.insert(rel, ok);
            }
            Err(err) => {
                if state.hashes.contains_key(&rel) || initial {
                    if json {
                        let line = serde_json::json!({
                            "ok": false,
                            "path": rel,
                            "error": redact_chat_text(&err),
                            "timestamp": format_utc_iso(unix_now_secs()),
                        });
                        println!(
                            "{}",
                            serde_json::to_string(&line)
                                .map_err(|e| CliFailure::runtime(e.to_string()))?
                        );
                    } else if !suppress_stderr {
                        eprintln!("[watch] read error '{rel}': {}", redact_chat_text(&err));
                    }
                }
                next_valid.insert(rel, false);
            }
        }
    }

    if initial && !json {
        let passed = next_valid.values().filter(|v| **v).count();
        let failed = next_valid.len().saturating_sub(passed);
        println!(
            "[watch {}] watching directory '{}' ({} files: {} pass, {} fail)",
            format_utc_iso(unix_now_secs()),
            dir.display(),
            next_valid.len(),
            passed,
            failed
        );
    }

    state.hashes = next_hashes;
    state.valid = next_valid;
    Ok(())
}

pub fn run_validate_dir_watch(
    dir: &Path,
    strict_aws: bool,
    json: bool,
    interval_ms: u64,
    debounce_ms: u64,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let suppress_stderr = global.suppress_stderr_text();
    let dir_buf: PathBuf = dir.to_path_buf();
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

        let mut state = DirValidationState::default();
        evaluate_dir_cycle(&runtime, &dir_buf, strict_aws, json, suppress_stderr, &mut state, true)?;

        let mut watcher_state = spawn_fs_notify_channel(&dir_buf, true);
        let fallback_ms = interval_ms
            .clamp(MIN_WATCH_INTERVAL_MS, MAX_WATCH_INTERVAL_MS)
            .max(1000);
        let mut ticker = tokio::time::interval(Duration::from_millis(fallback_ms));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ticker.tick().await;
        let deb = Duration::from_millis(debounce_ms.min(MAX_WATCH_DEBOUNCE_MS));

        let res = loop {
            if cancel.is_cancelled() {
                break Err(CliFailure::cancelled("[watch] stopped by signal"));
            }
            tokio::select! {
                biased;
                () = cancel_notify.notified() => break Err(CliFailure::cancelled("[watch] stopped by signal")),
                recv = async {
                    match watcher_state.as_mut() {
                        Some((_, rx)) => rx.recv().await,
                        None => std::future::pending::<Option<()>>().await,
                    }
                } => {
                    if recv.is_none() {
                        watcher_state = None;
                    } else if debounce_ms > 0 {
                        tokio::select! {
                            biased;
                            () = cancel_notify.notified() => break Err(CliFailure::cancelled("[watch] stopped by signal")),
                            () = tokio::time::sleep(deb) => {}
                        }
                    }
                }
                _ = ticker.tick() => {}
            }
            evaluate_dir_cycle(
                &runtime,
                &dir_buf,
                strict_aws,
                json,
                suppress_stderr,
                &mut state,
                false,
            )?;
        };
        sig_task.abort();
        res
    })
}
