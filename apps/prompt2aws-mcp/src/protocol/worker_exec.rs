//! Work item types, worker execution helpers, busy/deadline replies, and shutdown signal listener (`MCP-2`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use p2a_ai::{AiProgressSink, NoopProgressSink};
use serde_json::{json, Value};

use crate::budget::{format_tool_error_result_for_era, MAX_RESPONSE_BYTES};
use crate::protocol::progress::{TransportProgressSink, WriterHandle};
pub(crate) use crate::protocol::tool_router::QueuedWorkItem;
use crate::protocol::tool_router::{execute_work_async, execute_work_sync_line};
use crate::rpc_framing::{
    is_valid_request_id, json_rpc_error, json_rpc_error_value, ToolExecError,
};
use crate::state::McpSharedState;

pub(crate) enum ClassifiedRpcItem {
    Notification,
    ImmediateReply(Value),
    Work(QueuedWorkItem),
}

pub(crate) fn extract_progress_token(params: &Value) -> Option<Value> {
    let tok = params.get("_meta")?.get("progressToken")?;
    if is_valid_request_id(tok) {
        Some(tok.clone())
    } else {
        None
    }
}

pub(crate) fn is_async_work(item: &QueuedWorkItem) -> bool {
    crate::tools::is_async_rpc_call(&item.method, &item.params)
}

pub(crate) fn finish_active_request(shared: &McpSharedState, req_key: &str) {
    shared.finish_active_request(req_key);
}

pub(crate) enum WorkItem {
    Single(Box<QueuedWorkItem>),
    Batch(Vec<ClassifiedRpcItem>),
}

pub(crate) async fn process_work_item(
    shared: &Arc<McpSharedState>,
    writer: &WriterHandle,
    work: WorkItem,
    deadline: Duration,
) {
    match work {
        WorkItem::Single(item) => {
            if let Some(out) = run_single_work_line(shared, writer, *item, deadline).await {
                let _ = writer.send_reply(out).await;
            }
        }
        WorkItem::Batch(items) => {
            let mut replies = Vec::new();
            for item in items {
                match item {
                    ClassifiedRpcItem::Notification => {}
                    ClassifiedRpcItem::ImmediateReply(v) => replies.push(v),
                    ClassifiedRpcItem::Work(w) => {
                        if let Some(r) = run_single_work_line(shared, writer, w, deadline).await {
                            if let Ok(v) = serde_json::from_str::<Value>(&r) {
                                replies.push(v);
                            }
                        }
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

pub(crate) async fn run_single_work_line(
    shared: &Arc<McpSharedState>,
    writer: &WriterHandle,
    work: QueuedWorkItem,
    deadline: Duration,
) -> Option<String> {
    let cancel = work.cancel_signal.clone();
    if cancel.is_cancelled() {
        finish_active_request(shared, &work.req_key);
        return None;
    }
    let finished = Arc::new(AtomicBool::new(false));
    let req_id = work.req_id.clone();
    let req_key = work.req_key.clone();
    let method = work.method.clone();
    let era = work.protocol_era;

    let timed = if is_async_work(&work) {
        let sink: Box<dyn AiProgressSink> = match work.progress_token.clone() {
            Some(tok) => Box::new(TransportProgressSink::new(
                tok,
                Arc::clone(&finished),
                cancel.flag_arc(),
                writer.clone(),
            )),
            None => Box::new(NoopProgressSink),
        };
        tokio::time::timeout(deadline, execute_work_async(&work, sink.as_ref()))
            .await
            .map(|v| v.to_string())
    } else {
        let blocking_fut = tokio::task::spawn_blocking(move || execute_work_sync_line(&work));
        match tokio::time::timeout(deadline, blocking_fut).await {
            Ok(Ok(line)) => Ok(line),
            Ok(Err(_join_err)) => Ok(json_rpc_error_value(
                req_id.clone(),
                -32603,
                "internal MCP worker panic/join error",
            )
            .to_string()),
            Err(elapsed) => Err(elapsed),
        }
    };

    finished.store(true, Ordering::Release);
    finish_active_request(shared, &req_key);

    if cancel.is_cancelled() {
        return None;
    }
    match timed {
        Ok(line) if line.len() > MAX_RESPONSE_BYTES => Some(json_rpc_error(
            Value::Null,
            -32000,
            "MCP response exceeded bounded byte limit",
        )),
        Ok(line) => Some(line),
        Err(_) => {
            cancel.cancel();
            if method == "tools/call" {
                let err = ToolExecError::new(
                    "DEADLINE_EXCEEDED",
                    format!("MCP tool exceeded deadline ({}s)", deadline.as_secs()),
                    true,
                    -32000,
                );
                Some(
                    json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": format_tool_error_result_for_era(&req_id, era, err)
                    })
                    .to_string(),
                )
            } else {
                Some(
                    json_rpc_error_value(req_id, -32000, "MCP request exceeded deadline")
                        .to_string(),
                )
            }
        }
    }
}

pub(crate) fn make_busy_reply(work: &QueuedWorkItem) -> Value {
    if work.method == "tools/call" {
        let err = ToolExecError::new(
            "TOOL_POOL_BUSY",
            "MCP worker queue is full; retry shortly",
            true,
            -32000,
        );
        json!({
            "jsonrpc": "2.0",
            "id": work.req_id,
            "result": format_tool_error_result_for_era(&work.req_id, work.protocol_era, err)
        })
    } else {
        json_rpc_error_value(
            work.req_id.clone(),
            -32000,
            "TOOL_POOL_BUSY: MCP worker queue is full",
        )
    }
}

pub(crate) async fn wait_shutdown_signal() {
    #[cfg(unix)]
    {
        if let Ok(mut term) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = term.recv() => {},
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
