//! Async HTTP work execution, cancellation polling, and SSE subscription streaming (`M3-3`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use p2a_ai::{AiProgressEvent, AiProgressSink, NoopProgressSink};
use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use p2a_security_core::Redactor;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Notify, OwnedSemaphorePermit};

use crate::protocol::budget::MAX_RESPONSE_BYTES;
use crate::protocol::dispatch::{is_async_work, QueuedWorkItem};
use crate::protocol::era::{ProtocolEra, META_SUBSCRIPTION_ID_KEY};
use crate::protocol::http_bridge::{McpHttpRejection, McpHttpResponse, McpHttpSseItem};
use crate::protocol::http_bridge_validate::{cap_http_json_reply, reject, ValidatedHttpRpc};
use crate::protocol::rpc_framing::json_rpc_error_value;
use crate::protocol::subscriptions::SubscriptionGuard;
use crate::protocol::subscriptions_parse::{check_subscription_targets_allowed, policy_toolsets};
use crate::protocol::tool_router::{execute_work_async, execute_work_sync};
use crate::protocol::{McpCancelSignal, McpExecutionContext, McpSharedState, SessionControlState};

pub(crate) const SSE_CHANNEL_CAPACITY: usize = 32;
const SSE_PROGRESS_MIN_INTERVAL_MS: u64 = 200;

pub(crate) struct HttpSseProgressSink {
    token: Value,
    seq: AtomicU64,
    started_at: Instant,
    last_emit_ms: AtomicU64,
    finished: Arc<AtomicBool>,
    cancel: Arc<AtomicCancelFlag>,
    tx: mpsc::Sender<McpHttpSseItem>,
}

impl HttpSseProgressSink {
    pub(crate) fn new(
        token: Value,
        finished: Arc<AtomicBool>,
        cancel: Arc<AtomicCancelFlag>,
        tx: mpsc::Sender<McpHttpSseItem>,
    ) -> Self {
        Self {
            token,
            seq: AtomicU64::new(0),
            started_at: Instant::now(),
            last_emit_ms: AtomicU64::new(u64::MAX),
            finished,
            cancel,
            tx,
        }
    }
}

impl AiProgressSink for HttpSseProgressSink {
    fn on_progress(&self, event: AiProgressEvent) {
        if self.finished.load(Ordering::Acquire) || self.cancel.is_cancelled() {
            return;
        }
        let elapsed_ms = self.started_at.elapsed().as_millis() as u64;
        let prev = self.last_emit_ms.load(Ordering::Acquire);
        if prev != u64::MAX && elapsed_ms.saturating_sub(prev) < SSE_PROGRESS_MIN_INTERVAL_MS {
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
        let data = json!({
            "jsonrpc": "2.0",
            "method": "notifications/progress",
            "params": {
                "progressToken": self.token,
                "progress": progress,
                "message": safe_msg
            }
        })
        .to_string();
        if data.len() <= MAX_RESPONSE_BYTES {
            let _ = self.tx.try_send(McpHttpSseItem {
                event: "message",
                data,
            });
        }
    }
}

pub(crate) type InflightCancelMap = BTreeMap<(String, String), Vec<(u64, McpCancelSignal)>>;

pub(crate) struct HttpInflightGuard {
    pub(crate) map: Arc<Mutex<InflightCancelMap>>,
    pub(crate) key: (String, String),
    pub(crate) uid: u64,
}

impl Drop for HttpInflightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.map.lock() {
            let remove_key = if let Some(list) = guard.get_mut(&self.key) {
                list.retain(|(id, _)| *id != self.uid);
                list.is_empty()
            } else {
                false
            };
            if remove_key {
                guard.remove(&self.key);
            }
        }
    }
}

pub(crate) fn clone_scratch_control(
    shared: &McpSharedState,
    client_name: &str,
) -> Option<SessionControlState> {
    let ctrl = shared.control.lock().ok()?;
    Some(SessionControlState {
        lifecycle: ctrl.lifecycle,
        negotiated_initialize_era: ProtocolEra::Modern20260728,
        discovery_seen: true,
        startup_read_only: ctrl.startup_read_only,
        read_only: ctrl.read_only,
        enabled_toolsets: ctrl.enabled_toolsets.clone(),
        tool_profile: ctrl.tool_profile,
        client_name: client_name.to_string(),
        min_log_level: ctrl.min_log_level,
        workspace_policy: None,
        effective_policy: ctrl.effective_policy.clone(),
        mcp_apps_enabled: ctrl.mcp_apps_enabled,
        client_supports_mcp_apps: false,
        client_supports_antigravity_ui: false,
    })
}

pub(crate) fn spawn_http_sse_work(
    work: QueuedWorkItem,
    deadline: Duration,
    permit: OwnedSemaphorePermit,
    inflight_guard: HttpInflightGuard,
    cancel: McpCancelSignal,
    progress_token: Option<Value>,
) -> McpHttpResponse {
    let (tx, rx) = mpsc::channel(SSE_CHANNEL_CAPACITY);
    tokio::spawn(async move {
        let _permit = permit;
        let _inflight = inflight_guard;
        let finished = Arc::new(AtomicBool::new(false));
        let cancel_for_close = cancel.clone();
        let tx_for_close = tx.clone();
        let reply = tokio::select! {
            biased;
            _ = tx_for_close.closed() => {
                cancel_for_close.cancel();
                None
            }
            res = run_http_work_with_deadline(
                work,
                deadline,
                cancel.clone(),
                progress_token.map(|tok| {
                    Box::new(HttpSseProgressSink::new(
                        tok,
                        Arc::clone(&finished),
                        cancel.flag_arc(),
                        tx.clone(),
                    )) as Box<dyn AiProgressSink>
                }),
            ) => res,
        };
        finished.store(true, Ordering::Release);
        if let Some(r) = reply {
            let data = cap_http_json_reply(r).to_string();
            let _ = tx
                .send(McpHttpSseItem {
                    event: "message",
                    data,
                })
                .await;
        }
    });
    McpHttpResponse::SseStream(rx)
}

pub(crate) async fn handle_http_subscriptions_listen(
    shared: &Arc<McpSharedState>,
    ctx: McpExecutionContext,
    client_label: &str,
    req_id: Value,
    validated: ValidatedHttpRpc,
    permit: OwnedSemaphorePermit,
    cancel: McpCancelSignal,
) -> Result<McpHttpResponse, McpHttpRejection> {
    if !validated.accepts_sse {
        return Err(reject(
            406,
            "SSE_ACCEPT_REQUIRED",
            "subscriptions/listen requires Accept: text/event-stream",
        ));
    }
    let policy = ctx.effective_policy();
    let enabled = policy_toolsets(&policy);
    let spec = match crate::protocol::subscriptions::parse_modern_listen_params(
        &validated.params,
        &enabled,
    ) {
        Ok(s) => s,
        Err((code, msg)) => {
            return Ok(McpHttpResponse::Json(json_rpc_error_value(
                req_id, code, &msg,
            )));
        }
    };
    if let Err((code, msg)) = check_subscription_targets_allowed(&policy, &spec.targets) {
        return Ok(McpHttpResponse::Json(json_rpc_error_value(
            req_id, code, &msg,
        )));
    }

    let owner_key = format!("http:{client_label}");
    let lifecycle_enabled = policy.allowed_toolsets.contains("lifecycle");
    let reg = shared
        .subscriptions
        .register_modern(
            Arc::clone(&shared.services),
            owner_key,
            req_id.clone(),
            lifecycle_enabled,
            spec,
        )
        .await;
    let (ack_frame, sub_rx, cancel_notify, sub_guard) = match reg {
        Ok(v) => v,
        Err((code, msg)) => {
            return Ok(McpHttpResponse::Json(json_rpc_error_value(
                req_id, code, &msg,
            )));
        }
    };

    Ok(spawn_subscription_sse_pump(
        req_id,
        ack_frame,
        sub_rx,
        cancel_notify,
        sub_guard,
        permit,
        cancel,
    ))
}

fn spawn_subscription_sse_pump(
    req_id: Value,
    ack_frame: String,
    mut sub_rx: mpsc::Receiver<String>,
    cancel_notify: Arc<Notify>,
    sub_guard: SubscriptionGuard,
    permit: OwnedSemaphorePermit,
    cancel: McpCancelSignal,
) -> McpHttpResponse {
    let (tx, rx) = mpsc::channel::<McpHttpSseItem>(SSE_CHANNEL_CAPACITY);
    let _ = tx.try_send(McpHttpSseItem {
        event: "message",
        data: ack_frame,
    });
    tokio::spawn(async move {
        let _permit = permit;
        let _guard = sub_guard;
        loop {
            if cancel.is_cancelled() || tx.is_closed() {
                break;
            }
            tokio::select! {
                biased;
                _ = tx.closed() => break,
                _ = cancel.notified() => break,
                _ = cancel_notify.notified() => break,
                maybe_msg = sub_rx.recv() => match maybe_msg {
                    Some(data) if data.len() <= MAX_RESPONSE_BYTES => {
                        if tx.send(McpHttpSseItem { event: "message", data }).await.is_err() {
                            break;
                        }
                    }
                    Some(_) => {}
                    None => {
                        if !cancel.is_cancelled() && !tx.is_closed() {
                            let done = json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "result": {
                                    "resultType": "complete",
                                    "status": "server_shutdown",
                                    "_meta": { META_SUBSCRIPTION_ID_KEY: req_id }
                                }
                            })
                            .to_string();
                            let _ = tx.send(McpHttpSseItem { event: "message", data: done }).await;
                        }
                        break;
                    }
                },
            }
        }
    });
    McpHttpResponse::SseStream(rx)
}

pub(crate) async fn run_http_work_with_deadline(
    work: QueuedWorkItem,
    deadline: Duration,
    cancel: McpCancelSignal,
    progress_sink: Option<Box<dyn AiProgressSink>>,
) -> Option<Value> {
    if cancel.is_cancelled() {
        return None;
    }
    let req_id = work.req_id.clone();
    let timed = tokio::select! {
        biased;
        _ = cancel.notified() => return None,
        res = async {
            if is_async_work(&work) {
                let sink: Box<dyn AiProgressSink> =
                    progress_sink.unwrap_or_else(|| Box::new(NoopProgressSink));
                tokio::time::timeout(deadline, execute_work_async(&work, sink.as_ref())).await
            } else {
                let blocking_fut = tokio::task::spawn_blocking(move || execute_work_sync(&work));
                match tokio::time::timeout(deadline, blocking_fut).await {
                    Ok(Ok(val)) => Ok(val),
                    Ok(Err(_)) => Ok(json_rpc_error_value(
                        req_id.clone(),
                        -32603,
                        "internal MCP worker panic/join error",
                    )),
                    Err(e) => Err(e),
                }
            }
        } => res,
    };
    if cancel.is_cancelled() {
        return None;
    }
    match timed {
        Ok(v) => Some(v),
        Err(_) => Some(json_rpc_error_value(
            req_id,
            -32002,
            "MCP HTTP request exceeded execution deadline",
        )),
    }
}
