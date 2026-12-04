//! Pure, runtime-independent progress events and callback sink for realtime AI self-healing (`AGENTS.md` §16.0).

use serde::{Deserialize, Serialize};

/// Lifecycle stages reported during AI generation/patching and bounded self-healing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiProgressStage {
    CallingProvider,
    Parsing,
    Validating,
    SelfHealing,
    RenderingPreview,
    Ready,
    Failed,
}

/// Structured progress event emitted cleanly across pure crates and forwarded to SSE by inbound adapters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiProgressEvent {
    pub request_id: String,
    pub provider: String,
    pub stage: AiProgressStage,
    pub round: u8,
    pub max_rounds: u8,
    pub message: String,
}

/// Pure synchronous progress sink trait (zero Tokio / OS / network dependency, WASM-clean).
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
