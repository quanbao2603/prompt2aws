//! Unit and contract tests for pure `p2a-ai` wire firewall, redaction, diff, and bounded healing.

pub(super) use std::collections::VecDeque;
pub(super) use std::future::Future;
pub(super) use std::pin::Pin;
pub(super) use std::sync::Mutex;
pub(super) use std::task::{Context, Poll, Waker};

pub(super) use p2a_ai::{
    extract_and_parse_wire_patch, run_semantic_healing_request, summarize_topology_patch,
    AiProgressEvent, AiProgressStage, FnProgressSink, HealRoundOutcome, NoopProgressSink,
    SemanticHealConfig, SemanticHealRequest, SemanticHealStatus,
};
pub(super) use p2a_catalog::CatalogRegistry;
pub(super) use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiImageAttachment,
    AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck, NetworkState,
    NeverCancelled, PortError, TokenUsage,
};
pub(super) use p2a_schema::layout::NodeLayoutOverride;
pub(super) use p2a_schema::{fingerprint_topology, parse_yaml, AiSelection};
pub(super) use p2a_validator::ValidatorOptions;

pub(super) const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

/// Minimal single-poll executor proving `p2a-ai` needs zero Tokio runtime.
pub(super) fn block_on_ready<F: Future>(fut: F) -> Option<F::Output> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Some(out),
        Poll::Pending => None,
    }
}

pub(super) struct ScriptedProvider {
    pub(super) replies: Mutex<VecDeque<String>>,
    pub(super) seen_prompts: Mutex<Vec<String>>,
    pub(super) seen_max_tokens: Mutex<Vec<u32>>,
}

impl ScriptedProvider {
    pub(super) fn new(replies: Vec<String>) -> Self {
        Self {
            replies: Mutex::new(VecDeque::from(replies)),
            seen_prompts: Mutex::new(Vec::new()),
            seen_max_tokens: Mutex::new(Vec::new()),
        }
    }

    pub(super) fn prompts(&self) -> Vec<String> {
        self.seen_prompts
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub(super) fn max_tokens(&self) -> Vec<u32> {
        self.seen_max_tokens
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

impl AiProviderPort for ScriptedProvider {
    fn provider_id(&self) -> &str {
        "scripted-mock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "scripted-mock".to_string(),
            model_id: "mock-1".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: 128 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-test".to_string(),
        }
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        if hooks.require_streaming {
            return Box::pin(async { Err(PortError::not_supported("streaming not supported")) });
        }
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            if let Ok(mut g) = self.seen_prompts.lock() {
                g.push(request.user_prompt.clone());
            }
            if let Ok(mut g) = self.seen_max_tokens.lock() {
                g.push(request.max_output_tokens);
            }
            let content = self
                .replies
                .lock()
                .ok()
                .and_then(|mut q| q.pop_front())
                .unwrap_or_else(|| "{}".to_string());
            Ok(AiCompletionResponse {
                provider_id: "scripted-mock".to_string(),
                model_id: "mock-1".to_string(),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(100),
                    output_tokens: Some(50),
                    total_tokens: Some(150),
                },
            })
        })
    }
}
