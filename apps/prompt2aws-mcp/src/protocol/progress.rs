//! Bounded stdout writer handle, OS thread writer task, and monotonic `notifications/progress` sink (`MCP-2`).

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use p2a_ai::{AiProgressEvent, AiProgressSink};
use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use p2a_security_core::Redactor;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Notify};

use crate::state::McpSharedState;

pub(crate) const WRITER_REPLY_CAPACITY: usize = 32;
pub(crate) const WRITER_NOTIFY_CAPACITY: usize = 32;
pub(crate) const MAX_WRITER_BYTES: usize = 2 * 1024 * 1024;
const PROGRESS_MIN_INTERVAL_MS: u64 = 250;
const STDOUT_OS_QUEUE_CAPACITY: usize = 8;

#[derive(Clone)]
pub(crate) struct WriterHandle {
    pub(crate) reply_tx: mpsc::Sender<String>,
    pub(crate) notify_tx: mpsc::Sender<String>,
    pub(crate) queued_bytes: Arc<AtomicUsize>,
    pub(crate) broken: Arc<AtomicBool>,
}

impl WriterHandle {
    pub(crate) async fn send_reply(&self, line: String) -> Result<(), ()> {
        if self.broken.load(Ordering::Acquire) {
            return Err(());
        }
        let len = line.len();
        self.queued_bytes.fetch_add(len, Ordering::AcqRel);
        if self.reply_tx.send(line).await.is_err() {
            self.queued_bytes.fetch_sub(len, Ordering::AcqRel);
            self.broken.store(true, Ordering::Release);
            return Err(());
        }
        Ok(())
    }

    pub(crate) async fn send_notification(&self, line: String) -> Result<(), ()> {
        if self.broken.load(Ordering::Acquire) {
            return Err(());
        }
        let len = line.len();
        self.queued_bytes.fetch_add(len, Ordering::AcqRel);
        if self.notify_tx.send(line).await.is_err() {
            self.queued_bytes.fetch_sub(len, Ordering::AcqRel);
            self.broken.store(true, Ordering::Release);
            return Err(());
        }
        Ok(())
    }

    pub(crate) fn try_send_notification(&self, line: String) {
        if self.broken.load(Ordering::Acquire) {
            return;
        }
        let len = line.len();
        let current = self.queued_bytes.load(Ordering::Acquire);
        if current.saturating_add(len) > MAX_WRITER_BYTES / 2 {
            return;
        }
        self.queued_bytes.fetch_add(len, Ordering::AcqRel);
        if self.notify_tx.try_send(line).is_err() {
            self.queued_bytes.fetch_sub(len, Ordering::AcqRel);
        }
    }
}

pub(crate) struct TransportProgressSink {
    token: Value,
    seq: AtomicU64,
    started_at: Instant,
    last_emit_ms: AtomicU64,
    finished: Arc<AtomicBool>,
    cancel: Arc<AtomicCancelFlag>,
    writer: WriterHandle,
}

impl TransportProgressSink {
    pub(crate) fn new(
        token: Value,
        finished: Arc<AtomicBool>,
        cancel: Arc<AtomicCancelFlag>,
        writer: WriterHandle,
    ) -> Self {
        Self {
            token,
            seq: AtomicU64::new(0),
            started_at: Instant::now(),
            last_emit_ms: AtomicU64::new(u64::MAX),
            finished,
            cancel,
            writer,
        }
    }
}

impl AiProgressSink for TransportProgressSink {
    fn on_progress(&self, event: AiProgressEvent) {
        if self.finished.load(Ordering::Acquire) || self.cancel.is_cancelled() {
            return;
        }
        let elapsed_ms = self.started_at.elapsed().as_millis() as u64;
        let prev = self.last_emit_ms.load(Ordering::Acquire);
        if prev != u64::MAX && elapsed_ms.saturating_sub(prev) < PROGRESS_MIN_INTERVAL_MS {
            return;
        }
        if self
            .last_emit_ms
            .compare_exchange(prev, elapsed_ms, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let progress = self.seq.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        let (safe_msg, _) = Redactor::new().redact_text(&event.message);
        let payload = json!({
            "jsonrpc": "2.0",
            "method": "notifications/progress",
            "params": {
                "progressToken": self.token,
                "progress": progress,
                "message": safe_msg
            }
        })
        .to_string();
        if !self.finished.load(Ordering::Acquire) && !self.cancel.is_cancelled() {
            self.writer.try_send_notification(payload);
        }
    }
}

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
