//! Read-only `/api/v1/documents/{id}/ai/ask` route (`WL-4`, `W-P2-3`).
//!
//! Answers questions about the architecture in Markdown without producing
//! `TopologyPatch` or mutating the document/revision; streams `ai_progress` and
//! incremental `ai_delta` SSE events via `CORE-P2-1` `complete_structured_streaming`.

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_core::Stream;
use p2a_application::{
    redact_chat_text, AskArchitectureRequest, AskArchitectureResponse, NewChatTurn,
    MAX_ASK_CONTEXT_BYTES, MAX_ASK_PROMPT_BYTES,
};
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiDeltaSink, AiProviderCapabilities, AiProviderPort,
    AiRetryObserver, ApprovalActor, BoxFuture, CancellationCheck, PortError,
};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::dto::{ApiError, API_CONTRACT_VERSION};
use crate::routes::{doc_not_found_error, server_join_error, unix_now_secs, CancelOnDrop};
use crate::state::ServerState;

#[derive(Debug, Deserialize)]
pub struct AiAskRequestDto {
    pub page_id: Option<String>,
    pub question: String,
    #[serde(default)]
    pub selected_nodes: Vec<String>,
    #[serde(default)]
    pub selected_containers: Vec<String>,
    #[serde(default)]
    pub model_profile_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub stream: bool,
}

#[derive(Debug, Serialize)]
pub struct AiAskResponseDto {
    pub api_version: &'static str,
    pub request_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub answer_markdown: String,
    pub prompt_redactions: usize,
}

struct AskDeltaSink {
    state: Arc<ServerState>,
    request_id: String,
    document_id: String,
    seq: AtomicU64,
    direct_tx: Option<mpsc::Sender<Event>>,
}

impl AskDeltaSink {
    fn emit_delta_frame(&self, delta: &str, done: bool) {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let clean = if delta.is_empty() {
            String::new()
        } else {
            redact_chat_text(delta)
        };
        let payload = serde_json::json!({
            "request_id": &self.request_id,
            "document_id": &self.document_id,
            "delta": clean,
            "seq": seq,
            "done": done,
        });
        self.state.emit_event("ai_delta", payload.clone());
        if let Some(ref tx) = self.direct_tx {
            let envelope = serde_json::json!({
                "schema_version": 1,
                "event": "ai_delta",
                "data": payload,
            });
            let _ = tx.try_send(
                Event::default()
                    .event("ai_delta")
                    .data(envelope.to_string()),
            );
        }
    }
}

impl AiDeltaSink for AskDeltaSink {
    fn on_delta(&self, delta: &str) {
        if !delta.is_empty() {
            self.emit_delta_frame(delta, false);
        }
    }
}

struct StreamingDeltaProvider {
    inner: Arc<dyn AiProviderPort>,
    delta_sink: Arc<dyn AiDeltaSink>,
}

impl AiProviderPort for StreamingDeltaProvider {
    fn provider_id(&self) -> &str {
        self.inner.provider_id()
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        self.inner.capabilities()
    }

    fn complete_structured<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        self.complete_structured_with_observer(request, cancel, None)
    }

    fn complete_structured_with_observer<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        self.inner.complete_structured_streaming(
            request,
            cancel,
            observer,
            Some(Arc::clone(&self.delta_sink)),
        )
    }

    fn complete_structured_streaming<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
        delta_sink: Option<Arc<dyn AiDeltaSink>>,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        self.inner.complete_structured_streaming(
            request,
            cancel,
            observer,
            delta_sink.or_else(|| Some(Arc::clone(&self.delta_sink))),
        )
    }
}

struct AskSseStream {
    rx: mpsc::Receiver<Event>,
    _cancel: CancelOnDrop,
}

impl Stream for AskSseStream {
    type Item = Result<Event, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(ev)) => Poll::Ready(Some(Ok(ev))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

async fn persist_ask_turns(
    state: &Arc<ServerState>,
    doc_id: &str,
    question_redacted: String,
    now: u64,
    resp: &AskArchitectureResponse,
) -> Result<(), ApiError> {
    let turns = [
        NewChatTurn {
            role: "user".to_string(),
            content: question_redacted,
            created_at: now,
        },
        NewChatTurn {
            role: "assistant".to_string(),
            content: redact_chat_text(&resp.answer_markdown),
            created_at: unix_now_secs(),
        },
    ];
    let services = Arc::clone(&state.services);
    let doc_id_owned = doc_id.to_string();
    let req_id = resp.request_id.clone();
    let model_id = resp.model_id.clone();
    tokio::task::spawn_blocking(move || {
        services
            .append_chat_turns(&doc_id_owned, Some(&req_id), Some(&model_id), &turns)
            .map_err(ApiError::from_app)
    })
    .await
    .map_err(server_join_error)?
}

fn to_ask_dto(resp: AskArchitectureResponse) -> AiAskResponseDto {
    AiAskResponseDto {
        api_version: API_CONTRACT_VERSION,
        request_id: resp.request_id,
        provider_id: resp.provider_id,
        model_id: resp.model_id,
        answer_markdown: resp.answer_markdown,
        prompt_redactions: resp.prompt_redactions,
    }
}

/// `POST /api/v1/documents/{id}/ai/ask` — Read-only architecture Q&A with optional incremental SSE streaming.
pub async fn ai_ask_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Json(req): Json<AiAskRequestDto>,
) -> Result<Response, ApiError> {
    if req.question.trim().is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INVALID_INPUT",
            "question must not be empty",
            false,
        ));
    }
    if req.question.len() > MAX_ASK_PROMPT_BYTES {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "INPUT_TOO_LARGE",
            format!("question exceeds maximum {MAX_ASK_PROMPT_BYTES} bytes"),
            false,
        ));
    }

    let wants_sse = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("text/event-stream"));

    let services = Arc::clone(&state.services);
    let doc_id = id.clone();
    let doc = tokio::task::spawn_blocking(move || {
        services
            .workspace()
            .open_document(&doc_id)
            .map_err(ApiError::from_app)?
            .ok_or_else(doc_not_found_error)
    })
    .await
    .map_err(server_join_error)??;

    let resolved =
        super::ai::resolve_provider(&state, req.model_profile_id, req.provider, req.model)?;
    let now = unix_now_secs();
    let request_id = req
        .request_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("srv-ask-{now}"));
    let question_redacted = redact_chat_text(&req.question);
    let ask_req = AskArchitectureRequest {
        document_id: id.clone(),
        page_id: req.page_id,
        question: req.question,
        selected_nodes: req.selected_nodes,
        selected_containers: req.selected_containers,
        request_id: request_id.clone(),
        actor: ApprovalActor::WebUser,
        model_profile_id: None,
        provider: None,
        model: resolved.effective_model,
        max_output_tokens: resolved.max_output_tokens.unwrap_or(2048),
        max_context_bytes: MAX_ASK_CONTEXT_BYTES,
    };

    if wants_sse {
        let (tx, rx) = mpsc::channel::<Event>(64);
        let cancel_guard = CancelOnDrop::new();
        let cancel_flag = cancel_guard.arc();
        let state_bg = Arc::clone(&state);
        tokio::spawn(async move {
            let delta_sink = Arc::new(AskDeltaSink {
                state: Arc::clone(&state_bg),
                request_id: request_id.clone(),
                document_id: id.clone(),
                seq: AtomicU64::new(0),
                direct_tx: Some(tx.clone()),
            });
            let provider = StreamingDeltaProvider {
                inner: resolved.provider,
                delta_sink: Arc::clone(&delta_sink) as Arc<dyn AiDeltaSink>,
            };
            let progress_sink = super::ai::make_progress_sink(&state_bg);
            match state_bg
                .services
                .ask_architecture_question_with_progress(
                    &provider,
                    &doc,
                    &ask_req,
                    cancel_flag.as_ref(),
                    &progress_sink,
                )
                .await
            {
                Ok(resp) => {
                    if delta_sink.seq.load(Ordering::Relaxed) == 0
                        && !resp.answer_markdown.is_empty()
                    {
                        delta_sink.emit_delta_frame(&resp.answer_markdown, false);
                    }
                    delta_sink.emit_delta_frame("", true);
                    let _ = persist_ask_turns(&state_bg, &id, question_redacted, now, &resp).await;
                    if let Ok(done_json) = serde_json::to_string(&to_ask_dto(resp)) {
                        let _ = tx
                            .send(Event::default().event("ai_ask_done").data(done_json))
                            .await;
                    }
                }
                Err(err) => {
                    let api_err = ApiError::from_app(err);
                    let err_json = serde_json::json!({
                        "code": api_err.envelope.code,
                        "message": api_err.envelope.message,
                        "retryable": api_err.envelope.retryable,
                    })
                    .to_string();
                    let _ = tx
                        .send(Event::default().event("ai_ask_error").data(err_json))
                        .await;
                }
            }
        });
        let mut resp = Sse::new(AskSseStream {
            rx,
            _cancel: cancel_guard,
        })
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response();
        resp.headers_mut()
            .insert("x-accel-buffering", HeaderValue::from_static("no"));
        return Ok(resp);
    }

    let progress_sink = super::ai::make_progress_sink(&state);
    let cancel_guard = CancelOnDrop::new();
    let resp = if req.stream {
        let delta_sink = Arc::new(AskDeltaSink {
            state: Arc::clone(&state),
            request_id,
            document_id: id.clone(),
            seq: AtomicU64::new(0),
            direct_tx: None,
        });
        let provider = StreamingDeltaProvider {
            inner: resolved.provider,
            delta_sink: Arc::clone(&delta_sink) as Arc<dyn AiDeltaSink>,
        };
        let r = state
            .services
            .ask_architecture_question_with_progress(
                &provider,
                &doc,
                &ask_req,
                cancel_guard.flag(),
                &progress_sink,
            )
            .await
            .map_err(ApiError::from_app)?;
        if delta_sink.seq.load(Ordering::Relaxed) == 0 && !r.answer_markdown.is_empty() {
            delta_sink.emit_delta_frame(&r.answer_markdown, false);
        }
        delta_sink.emit_delta_frame("", true);
        r
    } else {
        state
            .services
            .ask_architecture_question_with_progress(
                resolved.provider.as_ref(),
                &doc,
                &ask_req,
                cancel_guard.flag(),
                &progress_sink,
            )
            .await
            .map_err(ApiError::from_app)?
    };

    persist_ask_turns(&state, &id, question_redacted, now, &resp).await?;
    Ok(Json(to_ask_dto(resp)).into_response())
}
