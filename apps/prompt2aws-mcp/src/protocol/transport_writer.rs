//! Dedicated `p2a-mcp-stdout` OS thread writer preventing blocking pipe flushes
//! from stalling the Tokio async worker pool (`M-P1-4`).

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use tokio::sync::{mpsc, Notify};

use crate::protocol::McpSharedState;

const STDOUT_OS_QUEUE_CAPACITY: usize = 8;

pub(crate) struct StdoutWriterTask {
    forwarder: tokio::task::JoinHandle<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl StdoutWriterTask {
    pub(crate) async fn finish(self) {
        let _ = self.forwarder.await;
        if let Some(handle) = self.thread {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = handle.join();
            })
            .await;
        }
    }
}

pub(crate) fn spawn_stdout_writer<W>(
    mut writer_sink: W,
    mut reply_rx: mpsc::Receiver<String>,
    mut notify_rx: mpsc::Receiver<String>,
    queued_bytes: Arc<AtomicUsize>,
    broken: Arc<AtomicBool>,
    broken_notify: Arc<Notify>,
    shared: Arc<McpSharedState>,
) -> StdoutWriterTask
where
    W: Write + Send + 'static,
{
    let (out_tx, mut out_rx) = mpsc::channel::<String>(STDOUT_OS_QUEUE_CAPACITY);

    let os_bytes = Arc::clone(&queued_bytes);
    let os_broken = Arc::clone(&broken);
    let os_broken_notify = Arc::clone(&broken_notify);
    let os_shared = Arc::clone(&shared);
    let thread = std::thread::Builder::new()
        .name("p2a-mcp-stdout".to_string())
        .spawn(move || {
            while let Some(line) = out_rx.blocking_recv() {
                os_bytes.fetch_sub(line.len(), Ordering::AcqRel);
                if writeln!(writer_sink, "{line}").is_err() || writer_sink.flush().is_err() {
                    os_broken.store(true, Ordering::Release);
                    os_broken_notify.notify_waiters();
                    os_shared.cancel_all_active();
                    break;
                }
            }
        })
        .ok();
    if thread.is_none() {
        broken.store(true, Ordering::Release);
        broken_notify.notify_waiters();
        shared.cancel_all_active();
    }

    let fwd_bytes = queued_bytes;
    let fwd_broken = broken;
    let forwarder = tokio::spawn(async move {
        loop {
            if fwd_broken.load(Ordering::Acquire) {
                break;
            }
            tokio::select! {
                biased;
                maybe_notify = notify_rx.recv() => match maybe_notify {
                    Some(n) => {
                        if !send_or_sub(&out_tx, &fwd_bytes, n).await {
                            break;
                        }
                    }
                    None => {
                        while let Ok(r) = reply_rx.try_recv() {
                            if !send_or_sub(&out_tx, &fwd_bytes, r).await {
                                break;
                            }
                        }
                        break;
                    }
                },
                maybe_reply = reply_rx.recv() => match maybe_reply {
                    Some(r) => {
                        while let Ok(n) = notify_rx.try_recv() {
                            if !send_or_sub(&out_tx, &fwd_bytes, n).await {
                                return;
                            }
                        }
                        if fwd_broken.load(Ordering::Acquire)
                            || !send_or_sub(&out_tx, &fwd_bytes, r).await
                        {
                            break;
                        }
                    }
                    None => {
                        while let Ok(n) = notify_rx.try_recv() {
                            if !send_or_sub(&out_tx, &fwd_bytes, n).await {
                                break;
                            }
                        }
                        break;
                    }
                },
            }
        }
    });

    StdoutWriterTask { forwarder, thread }
}

async fn send_or_sub(tx: &mpsc::Sender<String>, bytes: &AtomicUsize, line: String) -> bool {
    let len = line.len();
    if tx.send(line).await.is_err() {
        bytes.fetch_sub(len, Ordering::AcqRel);
        return false;
    }
    true
}
