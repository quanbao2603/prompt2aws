//! Bounded Server-Sent Events (SSE) stream route (`schema_version = 1`, max 16 concurrent streams).

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_core::Stream;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::state::{ServerState, MAX_CONCURRENT_SSE_STREAMS};

struct SseEventStream {
    rx: tokio::sync::mpsc::Receiver<Event>,
    state: Arc<ServerState>,
}

impl Stream for SseEventStream {
    type Item = Result<Event, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(ev)) => Poll::Ready(Some(Ok(ev))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for SseEventStream {
    fn drop(&mut self) {
        let mut cur = self.state.active_sse_streams.load(Ordering::SeqCst);
        while cur > 0 {
            match self.state.active_sse_streams.compare_exchange(
                cur,
                cur - 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(next) => cur = next,
            }
        }
    }
}

/// `GET /api/v1/events` — Bounded SSE stream (`schema_version = 1`, max 16 concurrent streams).
pub async fn sse_events_handler(State(state): State<Arc<ServerState>>) -> Response {
    let prev = state.active_sse_streams.fetch_add(1, Ordering::SeqCst);
    if prev >= MAX_CONCURRENT_SSE_STREAMS {
        state.active_sse_streams.fetch_sub(1, Ordering::SeqCst);
        return ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "SSE_STREAM_LIMIT_REACHED",
            format!("maximum concurrent SSE streams ({MAX_CONCURRENT_SSE_STREAMS}) reached"),
            true,
        )
        .into_response();
    }
    if prev == 0 {
        state.sse_notify.notify_one();
    }

    let (tx, rx) = tokio::sync::mpsc::channel::<Event>(32);
    let mut bcast = state.events_tx.subscribe();
    let _ = tx.try_send(
        Event::default().event("connected").data(
            serde_json::json!({
                "schema_version": 1,
                "event": "connected",
                "data": {
                    "api_version": API_CONTRACT_VERSION,
                    "workspace_revision_digest": state.workspace_revision_digest(),
                }
            })
            .to_string(),
        ),
    );

    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                _ = tx.closed() => break,
                recv = bcast.recv() => match recv {
                    Ok(payload) => {
                        if tx
                            .send(Event::default().event("p2a").data(payload))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    });

    Sse::new(SseEventStream { rx, state })
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(20)))
        .into_response()
}
