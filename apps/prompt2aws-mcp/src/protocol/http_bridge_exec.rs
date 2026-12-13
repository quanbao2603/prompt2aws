//! Async HTTP work execution, cancellation polling, and SSE subscription streaming (`M3-3`).

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use p2a_ai::{AiProgressSink, NoopProgressSink};
use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use serde_json::Value;
use tokio::sync::{mpsc, Notify, OwnedSemaphorePermit};

use crate::protocol::budget::MAX_RESPONSE_BYTES;
use crate::protocol::dispatch::{is_async_work, QueuedWorkItem};
use crate::protocol::http_bridge::{McpHttpRejection, McpHttpResponse, McpHttpSseItem};
use crate::protocol::http_bridge_validate::{
    cap_http_json_reply, reject, HttpSseProgressSink, ValidatedHttpRpc,
};
use crate::protocol::rpc_framing::json_rpc_error_value;
use crate::protocol::subscriptions::SubscriptionGuard;
use crate::protocol::subscriptions_wal::{check_subscription_targets_allowed, policy_toolsets};
use crate::protocol::tool_router::{execute_work_async, execute_work_sync};
use crate::protocol::{McpExecutionContext, McpSharedState, SessionControlState};

const MAX_UI_CLIENT_CACHE: usize = 64;
pub(crate) const SSE_CHANNEL_CAPACITY: usize = 32;

pub(crate) type InflightCancelMap = BTreeMap<(String, String), Vec<(u64, Arc<AtomicCancelFlag>)>>;

#[derive(Debug, Default)]
pub(crate) struct UiClientCache {
    order: VecDeque<String>,
    entries: BTreeMap<String, bool>,
}

impl UiClientCache {
    pub(crate) fn record(&mut self, client: &str, supported: bool) {
        if !self.entries.contains_key(client) {
            while self.order.len() >= MAX_UI_CLIENT_CACHE {
                if let Some(old) = self.order.pop_front() {
                    self.entries.remove(&old);
                }
            }
            self.order.push_back(client.to_string());
        }
        self.entries.insert(client.to_string(), supported);
    }

    pub(crate) fn get(&self, client: &str) -> bool {
        self.entries.get(client).copied().unwrap_or(false)
    }
}

pub(crate) struct HttpInflightGuard<'a> {
    pub(crate) map: &'a Mutex<InflightCancelMap>,
    pub(crate) key: (String, String),
    pub(crate) uid: u64,
}

impl Drop for HttpInflightGuard<'_> {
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
        discovery_seen: true,
        read_only: ctrl.read_only,
        enabled_toolsets: ctrl.enabled_toolsets.clone(),
        tool_profile: ctrl.tool_profile,
        client_name: client_name.to_string(),
        min_log_level: ctrl.min_log_level,
        workspace_policy: None,
        effective_policy: ctrl.effective_policy.clone(),
        mcp_apps_enabled: ctrl.mcp_apps_enabled,
        client_supports_mcp_apps: false,
    })
}

pub(crate) fn spawn_http_sse_work(
    work: QueuedWorkItem,
    deadline: Duration,
    permit: OwnedSemaphorePermit,
    cancel: Arc<AtomicCancelFlag>,
    progress_token: Option<Value>,
) -> McpHttpResponse {
    let (tx, rx) = mpsc::channel(SSE_CHANNEL_CAPACITY);
    tokio::spawn(async move {
        let _permit = permit;
        let finished = Arc::new(AtomicBool::new(false));
        let reply = run_http_work_with_deadline(
            work,
            deadline,
            Arc::clone(&cancel),
            progress_token.map(|tok| {
                Box::new(HttpSseProgressSink::new(
                    tok,
                    Arc::clone(&finished),
                    cancel,
                    tx.clone(),
                )) as Box<dyn AiProgressSink>
            }),
        )
        .await;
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
    cancel: Arc<AtomicCancelFlag>,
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
    let reg = shared
        .subscriptions
        .register_modern(Arc::clone(&shared.services), owner_key, spec)
        .await;
    let (_sub_id, ack_frame, sub_rx, cancel_notify, sub_guard) = match reg {
        Ok(v) => v,
        Err((code, msg)) => {
            return Ok(McpHttpResponse::Json(json_rpc_error_value(
                req_id, code, &msg,
            )));
        }
    };

    Ok(spawn_subscription_sse_pump(
        ack_frame,
        sub_rx,
        cancel_notify,
        sub_guard,
        permit,
        cancel,
    ))
}

fn spawn_subscription_sse_pump(
    ack_frame: String,
    mut sub_rx: mpsc::Receiver<String>,
    cancel_notify: Arc<Notify>,
    sub_guard: SubscriptionGuard,
    permit: OwnedSemaphorePermit,
    cancel: Arc<AtomicCancelFlag>,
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
                _ = cancel_notify.notified() => break,
                maybe_msg = sub_rx.recv() => match maybe_msg {
                    Some(data) if data.len() <= MAX_RESPONSE_BYTES => {
                        if tx.send(McpHttpSseItem { event: "message", data }).await.is_err() {
                            break;
                        }
                    }
                    Some(_) => {}
                    None => break,
                },
                _ = tokio::time::sleep(Duration::from_millis(25)) => {}
            }
        }
    });
    McpHttpResponse::SseStream(rx)
}

pub(crate) async fn run_http_work_with_deadline(
    work: QueuedWorkItem,
    deadline: Duration,
    cancel: Arc<AtomicCancelFlag>,
    progress_sink: Option<Box<dyn AiProgressSink>>,
) -> Option<Value> {
    if cancel.is_cancelled() {
        return None;
    }
    let req_id = work.req_id.clone();
    let timed = tokio::select! {
        biased;
        _ = wait_until_cancelled(&cancel) => return None,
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

async fn wait_until_cancelled(cancel: &AtomicCancelFlag) {
    while !cancel.is_cancelled() {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}
