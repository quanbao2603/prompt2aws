//! Bounded stdout writer handle and monotonic `notifications/progress` sink (`MCP-2`).

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use p2a_ai::{AiProgressEvent, AiProgressSink};
use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use p2a_security_core::Redactor;
use serde_json::{json, Value};
use tokio::sync::mpsc;

pub(crate) const WRITER_REPLY_CAPACITY: usize = 32;
pub(crate) const WRITER_NOTIFY_CAPACITY: usize = 32;
pub(crate) const MAX_WRITER_BYTES: usize = 2 * 1024 * 1024;
const PROGRESS_MIN_INTERVAL_MS: u64 = 250;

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
