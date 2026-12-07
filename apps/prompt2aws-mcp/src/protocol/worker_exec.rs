//! Worker execution helpers, busy/deadline replies, and shutdown signal listener (`MCP-2`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use p2a_ai::{AiProgressSink, NoopProgressSink};
use p2a_ports::CancellationCheck;
use serde_json::{json, Value};

use crate::protocol::budget::{format_tool_error_result, MAX_RESPONSE_BYTES};
use crate::protocol::dispatch::{
    finish_active_request, is_async_work, ClassifiedRpcItem, QueuedWorkItem,
};
use crate::protocol::progress::{TransportProgressSink, WriterHandle};
use crate::protocol::rpc_framing::{json_rpc_error, json_rpc_error_value, ToolExecError};
use crate::protocol::tool_router::{execute_work_async, execute_work_sync};
use crate::protocol::McpSharedState;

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
            if let Some(reply) = run_single_work(shared, writer, *item, deadline).await {
                let s = reply.to_string();
                let out = if s.len() > MAX_RESPONSE_BYTES {
                    json_rpc_error(
                        Value::Null,
                        -32000,
                        "MCP response exceeded bounded byte limit",
                    )
                } else {
                    s
                };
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
                        if let Some(r) = run_single_work(shared, writer, w, deadline).await {
                            replies.push(r);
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

pub(crate) async fn run_single_work(
    shared: &Arc<McpSharedState>,
    writer: &WriterHandle,
    work: QueuedWorkItem,
    deadline: Duration,
) -> Option<Value> {
    let cancel = Arc::clone(&work.cancel_flag);
    if cancel.is_cancelled() {
        finish_active_request(shared, &work.req_key);
        return None;
    }
    let finished = Arc::new(AtomicBool::new(false));
    let req_id = work.req_id.clone();
    let req_key = work.req_key.clone();
    let method = work.method.clone();

    let timed = if is_async_work(&work) {
        let sink: Box<dyn AiProgressSink> = match work.progress_token.clone() {
            Some(tok) => Box::new(TransportProgressSink::new(
                tok,
                Arc::clone(&finished),
                Arc::clone(&cancel),
                writer.clone(),
            )),
            None => Box::new(NoopProgressSink),
        };
        tokio::time::timeout(deadline, execute_work_async(&work, sink.as_ref())).await
    } else {
        let blocking_fut = tokio::task::spawn_blocking(move || execute_work_sync(&work));
        match tokio::time::timeout(deadline, blocking_fut).await {
            Ok(Ok(val)) => Ok(val),
            Ok(Err(_join_err)) => Ok(json_rpc_error_value(
                req_id.clone(),
                -32603,
                "internal MCP worker panic/join error",
            )),
            Err(elapsed) => Err(elapsed),
        }
    };

    finished.store(true, Ordering::Release);
    finish_active_request(shared, &req_key);

    if cancel.is_cancelled() {
        return None;
    }
    match timed {
        Ok(val) => Some(val),
        Err(_) => {
            cancel.cancel();
            if method == "tools/call" {
                let err = ToolExecError::new(
                    "DEADLINE_EXCEEDED",
                    format!("MCP tool exceeded deadline ({}s)", deadline.as_secs()),
                    true,
                    -32000,
                );
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": format_tool_error_result(&req_id, err)
                }))
            } else {
                Some(json_rpc_error_value(
                    req_id,
                    -32000,
                    "MCP request exceeded deadline",
                ))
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
            "result": format_tool_error_result(&work.req_id, err)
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
