use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use p2a_ports::AtomicCancelFlag;
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, Notify};

use super::run_watch_loop_cancellable;
use crate::commands::input::parse_document_bytes;
use crate::commands::CliFailure;

fn temp_watch_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("p2a_watch_{tag}_{}_{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    assert!(fs::create_dir_all(&dir).is_ok());
    dir
}

#[test]
fn watch_loop_updates_valid_output_preserves_on_broken_yaml_and_exits_130_on_cancel() {
    let dir = temp_watch_dir("c2_2");
    let src = dir.join("arch.p2a.yaml");
    let out = dir.join("arch.svg");

    let valid_v1 = include_str!("../../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
    assert!(fs::write(&src, valid_v1).is_ok());

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()
        .unwrap_or_else(|| unreachable!());

    let cancel = Arc::new(AtomicCancelFlag::new());
    let notify = Arc::new(Notify::new());
    let cancel_driver = Arc::clone(&cancel);
    let notify_driver = Arc::clone(&notify);
    let src_driver = src.clone();
    let out_driver = out.clone();
    let valid_v2 = valid_v1.replace("AWS Workload", "AWS Workload Watch V2");

    let res = rt.block_on(async move {
        let (cycle_tx, mut cycle_rx) = mpsc::unbounded_channel::<bool>();
        let driver = tokio::spawn(async move {
            // Phase 1: wait for initial valid render signal.
            let first = tokio::time::timeout(Duration::from_secs(5), cycle_rx.recv())
                .await
                .ok()
                .flatten();
            assert_eq!(first, Some(true), "initial valid render expected");
            let sha_before: [u8; 32] =
                Sha256::digest(fs::read(&out_driver).unwrap_or_default()).into();

            // Phase 2: write invalid YAML temporarily: watch must keep previous valid output intact.
            assert!(fs::write(&src_driver, "not: [valid: yaml").is_ok());
            let second = tokio::time::timeout(Duration::from_secs(5), cycle_rx.recv())
                .await
                .ok()
                .flatten();
            assert_eq!(second, Some(false), "expected parse-error cycle signal");
            let sha_during_err: [u8; 32] =
                Sha256::digest(fs::read(&out_driver).unwrap_or_default()).into();
            assert_eq!(sha_before, sha_during_err);

            // Phase 3: restore valid modified YAML: output hash must update.
            assert!(fs::write(&src_driver, valid_v2.as_bytes()).is_ok());
            let third = tokio::time::timeout(Duration::from_secs(5), cycle_rx.recv())
                .await
                .ok()
                .flatten();
            assert_eq!(third, Some(true), "expected updated valid render signal");
            let sha_after: [u8; 32] =
                Sha256::digest(fs::read(&out_driver).unwrap_or_default()).into();
            assert_ne!(sha_before, sha_after);

            cancel_driver.cancel();
            notify_driver.notify_waiters();
        });

        let out_cb = out.clone();
        let src_cb = src.clone();
        let watch_res = run_watch_loop_cancellable(&src, 200, true, cancel, notify, move |bytes| {
            let doc = match parse_document_bytes(bytes, Some(&src_cb)) {
                Ok(d) => d,
                Err(_) => {
                    let _ = cycle_tx.send(false);
                    return Err(CliFailure::validation("invalid document"));
                }
            };
            let rendered = format!("<svg data-title=\"{}\"/>", doc.meta.title);
            fs::write(&out_cb, rendered.as_bytes())
                .map_err(|e| CliFailure::runtime(e.to_string()))?;
            let _ = cycle_tx.send(true);
            Ok(())
        })
        .await;
        let _ = driver.await;
        watch_res
    });

    let err = res.err().unwrap_or_else(|| unreachable!());
    assert_eq!(err.code, 130);
    assert_eq!(err.error_code, "CANCELLED");
    assert!(err.message.contains("[watch] stopped by signal"));
    let _ = fs::remove_dir_all(&dir);
}
