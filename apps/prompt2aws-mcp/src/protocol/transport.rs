//! Bounded async stdio transport, worker pool, cooperative cancellation, and drain (`MCP-2`).

use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{mpsc, Mutex, Notify};
use tokio::task::JoinHandle;

use crate::protocol::budget::MAX_RESPONSE_BYTES;
use crate::protocol::dispatch::{
    classify_rpc_item, finish_active_request, ClassifiedRpcItem, MAX_BATCH_ITEMS,
};
use crate::protocol::progress::{WriterHandle, WRITER_NOTIFY_CAPACITY, WRITER_REPLY_CAPACITY};
use crate::protocol::rpc_framing::{
    json_rpc_error, json_rpc_line_too_long_error, read_bounded_line, BoundedLine,
    MAX_MCP_LINE_BYTES,
};
use crate::protocol::subscriptions_wal::run_stdio_subscription_listen;
use crate::protocol::worker_exec::{
    make_busy_reply, process_work_item, wait_shutdown_signal, WorkItem,
};
use crate::protocol::McpSharedState;

pub const DEFAULT_MAX_ACTIVE: usize = 4;
pub const DEFAULT_DEADLINE_SECS: u64 = 120;
const STDIN_CHANNEL_CAPACITY: usize = 32;
const WORK_QUEUE_CAPACITY: usize = 16;
const DEFAULT_DRAIN_MS: u64 = 2_000;

/// Configuration for the bounded async MCP stdio transport (`MCP-2`).
#[derive(Debug, Clone)]
pub struct McpTransportConfig {
    pub max_active: usize,
    pub deadline_secs: u64,
    pub graceful_drain_ms: u64,
}

impl Default for McpTransportConfig {
    fn default() -> Self {
        Self {
            max_active: DEFAULT_MAX_ACTIVE,
            deadline_secs: DEFAULT_DEADLINE_SECS,
            graceful_drain_ms: DEFAULT_DRAIN_MS,
        }
    }
}

enum InboundMsg {
    Line(String),
    TooLong,
}

/// Runs the bounded async MCP stdio transport against real OS `stdin`/`stdout`.
pub async fn run_bounded_stdio_transport(
    shared: Arc<McpSharedState>,
    cfg: McpTransportConfig,
) -> io::Result<()> {
    run_transport_with_io(
        shared,
        cfg,
        || io::BufReader::new(io::stdin()),
        io::stdout(),
        true,
    )
    .await
}

/// Runs the bounded async MCP transport over arbitrary `BufRead` / `Write` streams (testable in-process).
pub async fn run_transport_with_io<R, F, W>(
    shared: Arc<McpSharedState>,
    cfg: McpTransportConfig,
    make_reader: F,
    mut writer_sink: W,
    listen_os_signals: bool,
) -> io::Result<()>
where
    R: BufRead + 'static,
    F: FnOnce() -> R + Send + 'static,
    W: Write + Send + 'static,
{
    let max_active = cfg.max_active.clamp(1, 16);
    let deadline = Duration::from_secs(cfg.deadline_secs.clamp(5, 600));
    let drain_dur = Duration::from_millis(cfg.graceful_drain_ms);

    let (in_tx, mut in_rx) = mpsc::channel::<InboundMsg>(STDIN_CHANNEL_CAPACITY);
    let _reader_thread = std::thread::Builder::new()
        .name("p2a-mcp-stdin".to_string())
        .spawn(move || {
            let mut reader = make_reader();
            loop {
                match read_bounded_line(&mut reader, MAX_MCP_LINE_BYTES) {
                    Ok(BoundedLine::Eof) | Err(_) => break,
                    Ok(BoundedLine::TooLong) => {
                        if in_tx.blocking_send(InboundMsg::TooLong).is_err() {
                            break;
                        }
                    }
                    Ok(BoundedLine::Line(line)) => {
                        if in_tx.blocking_send(InboundMsg::Line(line)).is_err() {
                            break;
                        }
                    }
                }
            }
        });

    let (reply_tx, mut reply_rx) = mpsc::channel::<String>(WRITER_REPLY_CAPACITY);
    let (notify_tx, mut notify_rx) = mpsc::channel::<String>(WRITER_NOTIFY_CAPACITY);
    let queued_bytes = Arc::new(AtomicUsize::new(0));
    let broken_pipe = Arc::new(AtomicBool::new(false));
    let broken_notify = Arc::new(tokio::sync::Notify::new());
    let writer_handle = WriterHandle {
        reply_tx,
        notify_tx,
        queued_bytes: Arc::clone(&queued_bytes),
        broken: Arc::clone(&broken_pipe),
    };

    shared.subscriptions.rearm();
    let (legacy_sub_tx, mut legacy_sub_rx) = mpsc::channel::<String>(WRITER_NOTIFY_CAPACITY);
    shared.set_stdio_notify_sender(legacy_sub_tx);
    let legacy_writer = writer_handle.clone();
    let legacy_forwarder = tokio::spawn(async move {
        while let Some(msg) = legacy_sub_rx.recv().await {
            if legacy_writer.send_notification(msg).await.is_err() {
                break;
            }
        }
    });
    let sub_stop_notify = Arc::new(Notify::new());
    let mut sub_handles: Vec<JoinHandle<()>> = Vec::new();

    let shared_for_writer = Arc::clone(&shared);
    let writer_bytes = Arc::clone(&queued_bytes);
    let writer_broken = Arc::clone(&broken_pipe);
    let writer_broken_notify = Arc::clone(&broken_notify);
    let writer_task = tokio::spawn(async move {
        let write_line = |sink: &mut W, line: &str| -> bool {
            writer_bytes.fetch_sub(line.len(), Ordering::AcqRel);
            if writeln!(sink, "{line}").is_err() || sink.flush().is_err() {
                writer_broken.store(true, Ordering::Release);
                writer_broken_notify.notify_waiters();
                shared_for_writer.cancel_all_active();
                return false;
            }
            true
        };
        loop {
            tokio::select! {
                biased;
                maybe_notify = notify_rx.recv() => match maybe_notify {
                    Some(n) => {
                        if !write_line(&mut writer_sink, &n) { break; }
                    }
                    None => {
                        while let Ok(r) = reply_rx.try_recv() {
                            if !write_line(&mut writer_sink, &r) { break; }
                        }
                        break;
                    }
                },
                maybe_reply = reply_rx.recv() => match maybe_reply {
                    Some(r) => {
                        while let Ok(n) = notify_rx.try_recv() {
                            if !write_line(&mut writer_sink, &n) { break; }
                        }
                        if writer_broken.load(Ordering::Acquire) || !write_line(&mut writer_sink, &r) {
                            break;
                        }
                    }
                    None => {
                        while let Ok(n) = notify_rx.try_recv() {
                            if !write_line(&mut writer_sink, &n) { break; }
                        }
                        break;
                    }
                },
            }
        }
    });

    let (work_tx, work_rx) = mpsc::channel::<WorkItem>(WORK_QUEUE_CAPACITY);
    let shared_rx = Arc::new(Mutex::new(work_rx));
    let mut workers = Vec::with_capacity(max_active);
    for _ in 0..max_active {
        let rx = Arc::clone(&shared_rx);
        let w = writer_handle.clone();
        let s = Arc::clone(&shared);
        workers.push(tokio::spawn(async move {
            loop {
                let item = {
                    let mut guard = rx.lock().await;
                    guard.recv().await
                };
                let Some(work) = item else { break };
                process_work_item(&s, &w, work, deadline).await;
            }
        }));
    }

    let sig_term_or_ctrlc = listen_os_signals;
    loop {
        if broken_pipe.load(Ordering::Acquire) {
            break;
        }
        let msg = if sig_term_or_ctrlc {
            tokio::select! {
                m = in_rx.recv() => m,
                _ = broken_notify.notified() => break,
                _ = wait_shutdown_signal() => {
                    shared.cancel_all_active();
                    shared.subscriptions.begin_shutdown();
                    break;
                }
            }
        } else {
            tokio::select! {
                m = in_rx.recv() => m,
                _ = broken_notify.notified() => break,
            }
        };
        let Some(inbound) = msg else { break };
        match inbound {
            InboundMsg::TooLong => {
                let _ = writer_handle
                    .send_reply(json_rpc_line_too_long_error(MAX_MCP_LINE_BYTES))
                    .await;
            }
            InboundMsg::Line(line) => {
                dispatch_inbound_line(
                    &shared,
                    &work_tx,
                    &writer_handle,
                    &mut sub_handles,
                    &sub_stop_notify,
                    &broken_pipe,
                    &line,
                )
                .await;
            }
        }
    }

    drop(work_tx);
    sub_stop_notify.notify_waiters();
    shared.clear_stdio_notify_sender();
    shared.subscriptions.shutdown_and_await().await;
    let _ = tokio::time::timeout(drain_dur, async {
        for handle in sub_handles {
            let _ = handle.await;
        }
        let _ = legacy_forwarder.await;
    })
    .await;
    let drain = tokio::time::timeout(drain_dur, async {
        for handle in workers {
            let _ = handle.await;
        }
    })
    .await;
    if drain.is_err() {
        shared.cancel_all_active();
    }
    drop(writer_handle);
    let _ = writer_task.await;
    Ok(())
}

async fn dispatch_inbound_line(
    shared: &Arc<McpSharedState>,
    work_tx: &mpsc::Sender<WorkItem>,
    writer: &WriterHandle,
    sub_handles: &mut Vec<JoinHandle<()>>,
    sub_stop_notify: &Arc<Notify>,
    broken_pipe: &Arc<AtomicBool>,
    line: &str,
) {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return;
    }
    let parsed: Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(err) => {
            let _ = writer
                .send_reply(json_rpc_error(
                    Value::Null,
                    -32700,
                    &format!("Parse error: {err}"),
                ))
                .await;
            return;
        }
    };

    match parsed {
        Value::Object(_) => match classify_rpc_item(shared, parsed, false) {
            ClassifiedRpcItem::Notification => {}
            ClassifiedRpcItem::ImmediateReply(v) => {
                let _ = writer.send_reply(v.to_string()).await;
            }
            ClassifiedRpcItem::Work(work) => {
                if work.method == "subscriptions/listen" {
                    sub_handles.retain(|h| !h.is_finished());
                    sub_handles.push(tokio::spawn(run_stdio_subscription_listen(
                        Arc::clone(shared),
                        work,
                        writer.clone(),
                        Arc::clone(sub_stop_notify),
                        Arc::clone(broken_pipe),
                    )));
                    return;
                }
                if let Err(err) = work_tx.try_send(WorkItem::Single(Box::new(work))) {
                    if let WorkItem::Single(w) = err.into_inner() {
                        finish_active_request(shared, &w.req_key);
                        let busy = make_busy_reply(&w);
                        let _ = writer.send_reply(busy.to_string()).await;
                    }
                }
            }
        },
        Value::Array(items) => {
            if items.is_empty() || items.len() > MAX_BATCH_ITEMS {
                let _ = writer
                    .send_reply(json_rpc_error(
                        Value::Null,
                        -32600,
                        &format!("invalid JSON-RPC batch: expected 1..={MAX_BATCH_ITEMS} items"),
                    ))
                    .await;
                return;
            }
            let classified: Vec<ClassifiedRpcItem> = items
                .into_iter()
                .map(|it| classify_rpc_item(shared, it, true))
                .collect();
            let has_work = classified
                .iter()
                .any(|c| matches!(c, ClassifiedRpcItem::Work(_)));
            if !has_work {
                let replies: Vec<Value> = classified
                    .into_iter()
                    .filter_map(|c| match c {
                        ClassifiedRpcItem::ImmediateReply(v) => Some(v),
                        _ => None,
                    })
                    .collect();
                if !replies.is_empty() {
                    let s = Value::Array(replies).to_string();
                    if s.len() <= MAX_RESPONSE_BYTES {
                        let _ = writer.send_reply(s).await;
                    } else {
                        let _ = writer
                            .send_reply(json_rpc_error(
                                Value::Null,
                                -32000,
                                "MCP batch response exceeded bounded byte limit",
                            ))
                            .await;
                    }
                }
                return;
            }
            if let Err(err) = work_tx.try_send(WorkItem::Batch(classified)) {
                if let WorkItem::Batch(list) = err.into_inner() {
                    let mut replies = Vec::new();
                    for item in list {
                        match item {
                            ClassifiedRpcItem::Notification => {}
                            ClassifiedRpcItem::ImmediateReply(v) => replies.push(v),
                            ClassifiedRpcItem::Work(w) => {
                                finish_active_request(shared, &w.req_key);
                                replies.push(make_busy_reply(&w));
                            }
                        }
                    }
                    if !replies.is_empty() {
                        let s = Value::Array(replies).to_string();
                        let out = if s.len() > MAX_RESPONSE_BYTES {
                            json_rpc_error(
                                Value::Null,
                                -32000,
                                "MCP batch response exceeded bounded byte limit",
                            )
                        } else {
                            s
                        };
                        let _ = writer.send_reply(out).await;
                    }
                }
            }
        }
        _ => {
            let _ = writer
                .send_reply(json_rpc_error(
                    Value::Null,
                    -32600,
                    "invalid JSON-RPC 2.0 request: expected object or batch array",
                ))
                .await;
        }
    }
}
