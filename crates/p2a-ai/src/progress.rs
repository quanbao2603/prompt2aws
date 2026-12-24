//! Pure, runtime-independent progress events and callback sink for realtime AI self-healing (`AGENTS.md` §16.0).

use std::sync::{Arc, Mutex};

use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiDeltaSink, AiExecutionHooks, AiProviderPort,
    AiRetryAttemptEvent, AiRetryObserver, CancellationCheck, PortError,
};
use p2a_security_core::Redactor;
use serde::{Deserialize, Serialize};

pub const AI_PROGRESS_SCHEMA_VERSION: u32 = 1;

const fn default_progress_schema_version() -> u32 {
    AI_PROGRESS_SCHEMA_VERSION
}

/// Lifecycle stages reported during AI generation/patching and bounded self-healing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiProgressStage {
    CallingProvider,
    RetryingProvider,
    AnalyzingSpec,
    DecomposingBlueprint,
    SynthesizingPage,
    AuditingCoverage,
    Parsing,
    Validating,
    SelfHealing,
    RenderingPreview,
    Ready,
    Failed,
}

/// Optional bounded retry metadata attached to `AiProgressStage::RetryingProvider` events (`WL-4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiRetryProgress {
    pub attempt: u8,
    pub max_attempts: u8,
    pub status_code: Option<u16>,
    pub delay_ms: u64,
    pub retryable: bool,
}

/// Structured progress event emitted cleanly across pure crates and forwarded to SSE by inbound adapters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiProgressEvent {
    #[serde(default = "default_progress_schema_version")]
    pub schema_version: u32,
    pub request_id: String,
    pub provider: String,
    pub stage: AiProgressStage,
    pub round: u8,
    pub max_rounds: u8,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<AiRetryProgress>,
}

impl AiProgressEvent {
    pub fn new(
        request_id: impl Into<String>,
        provider: impl Into<String>,
        stage: AiProgressStage,
        round: u8,
        max_rounds: u8,
        message: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: AI_PROGRESS_SCHEMA_VERSION,
            request_id: request_id.into(),
            provider: provider.into(),
            stage,
            round,
            max_rounds,
            message: message.into(),
            retry: None,
        }
    }
}

/// Pure synchronous progress sink trait (zero Tokio, OS, or network dependencies).
pub trait AiProgressSink: Send + Sync {
    fn on_progress(&self, event: AiProgressEvent);
}

/// Default no-op sink used when callers do not stream progress.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopProgressSink;

impl AiProgressSink for NoopProgressSink {
    fn on_progress(&self, _event: AiProgressEvent) {}
}

/// Pure closure-backed `AiProgressSink` adapter.
pub struct FnProgressSink<F>(pub F);

impl<F> std::fmt::Debug for FnProgressSink<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FnProgressSink").finish()
    }
}

impl<F> AiProgressSink for FnProgressSink<F>
where
    F: Fn(AiProgressEvent) + Send + Sync,
{
    fn on_progress(&self, event: AiProgressEvent) {
        (self.0)(event);
    }
}

struct QueuedRetryObserver {
    queue: Arc<Mutex<Vec<AiRetryAttemptEvent>>>,
}

impl AiRetryObserver for QueuedRetryObserver {
    fn on_retry(&self, event: &AiRetryAttemptEvent) {
        let mut guard = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        guard.push(event.clone());
    }
}

/// Cohesive request bundle for [`complete_structured_request`].
pub struct CompleteStructuredRequest<'a> {
    pub provider: &'a dyn AiProviderPort,
    pub request: AiCompletionRequest,
    pub event_request_id: &'a str,
    pub cancel: &'a dyn CancellationCheck,
    pub progress: &'a dyn AiProgressSink,
    pub delta_sink: Option<Arc<dyn AiDeltaSink>>,
    pub require_streaming: bool,
    pub round: u8,
    pub max_rounds: u8,
}

impl std::fmt::Debug for CompleteStructuredRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompleteStructuredRequest")
            .field("provider", &self.provider.provider_id())
            .field("event_request_id", &self.event_request_id)
            .field("require_streaming", &self.require_streaming)
            .field("round", &self.round)
            .field("max_rounds", &self.max_rounds)
            .finish()
    }
}

/// Invokes `AiProviderPort::complete` with retry telemetry bridged to `progress`.
pub async fn complete_structured_with_progress(
    provider: &dyn AiProviderPort,
    request: AiCompletionRequest,
    event_request_id: &str,
    cancel: &dyn CancellationCheck,
    progress: &dyn AiProgressSink,
    round: u8,
    max_rounds: u8,
) -> Result<AiCompletionResponse, PortError> {
    complete_structured_request(CompleteStructuredRequest {
        provider,
        request,
        event_request_id,
        cancel,
        progress,
        delta_sink: None,
        require_streaming: false,
        round,
        max_rounds,
    })
    .await
}

/// Invokes `AiProviderPort::complete` with retry telemetry AND optional streaming delta sink (`ADR-023`).
pub async fn complete_structured_request(
    req: CompleteStructuredRequest<'_>,
) -> Result<AiCompletionResponse, PortError> {
    let CompleteStructuredRequest {
        provider,
        request,
        event_request_id,
        cancel,
        progress,
        delta_sink,
        require_streaming,
        round,
        max_rounds,
    } = req;
    let provider_id = provider.provider_id().to_string();
    let queue: Arc<Mutex<Vec<AiRetryAttemptEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let observer: Arc<dyn AiRetryObserver> = Arc::new(QueuedRetryObserver {
        queue: Arc::clone(&queue),
    });
    let redactor = Redactor::new();
    let hooks = AiExecutionHooks {
        observer: Some(observer),
        delta_sink,
        require_streaming,
    };
    let mut fut = provider.complete(request, hooks, cancel);
    let drain = || {
        let events = {
            let mut guard = queue.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *guard)
        };
        for ev in events {
            let (clean_msg, _) = redactor.redact_text(&ev.message);
            let mut progress_ev = AiProgressEvent::new(
                event_request_id,
                provider_id.clone(),
                AiProgressStage::RetryingProvider,
                round,
                max_rounds,
                clean_msg,
            );
            progress_ev.retry = Some(AiRetryProgress {
                attempt: ev.attempt,
                max_attempts: ev.max_attempts,
                status_code: ev.status_code,
                delay_ms: ev.delay_ms,
                retryable: ev.retryable,
            });
            progress.on_progress(progress_ev);
        }
    };
    let result = std::future::poll_fn(|cx| {
        let poll = fut.as_mut().poll(cx);
        drain();
        poll
    })
    .await;
    drain();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retrying_provider_event_serializes_schema_version_and_retry_detail() {
        let mut ev = AiProgressEvent::new(
            "req-1",
            "openai",
            AiProgressStage::RetryingProvider,
            1,
            3,
            "openai HTTP 503 (attempt 1/5); retrying in 1000ms",
        );
        ev.retry = Some(AiRetryProgress {
            attempt: 1,
            max_attempts: 5,
            status_code: Some(503),
            delay_ms: 1000,
            retryable: true,
        });
        let json = serde_json::to_value(&ev).ok();
        assert!(json.is_some());
        if let Some(v) = json {
            assert_eq!(v["schema_version"], 1);
            assert_eq!(v["stage"], "retrying_provider");
            assert_eq!(v["retry"]["attempt"], 1);
            assert_eq!(v["retry"]["max_attempts"], 5);
            assert_eq!(v["retry"]["status_code"], 503);
            assert_eq!(v["retry"]["delay_ms"], 1000);
            assert_eq!(v["retry"]["retryable"], true);
        }

        let legacy = r#"{"request_id":"r","provider":"mock","stage":"ready","round":1,"max_rounds":3,"message":"ok"}"#;
        let parsed: Result<AiProgressEvent, _> = serde_json::from_str(legacy);
        assert!(parsed.is_ok());
        if let Ok(p) = parsed {
            assert_eq!(p.schema_version, 1);
            assert_eq!(p.retry, None);
        }
    }
}
