//! Profile-level `AiProviderPort` wrapper injecting per-profile `reasoning_effort` and
//! `max_output_tokens` controls (`Wave U8 / P1-4`, moved from `p2a-infrastructure` in `S2-3`).

use std::sync::Arc;

use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProviderCapabilities,
    AiProviderPort, BoxFuture, CancellationCheck, PortError, ReasoningEffort,
};

use super::types::{MAX_MODEL_MAX_OUTPUT_TOKENS, MIN_MODEL_MAX_OUTPUT_TOKENS};

/// Thin `AiProviderPort` decorator clamping `max_output_tokens` and applying profile
/// `reasoning_effort` without altering prompt/healer request schemas.
pub struct ProfileTunedAiProvider {
    inner: Arc<dyn AiProviderPort>,
    reasoning_effort: Option<ReasoningEffort>,
    max_output_tokens: Option<u32>,
}

impl std::fmt::Debug for ProfileTunedAiProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProfileTunedAiProvider")
            .field("provider_id", &self.inner.provider_id())
            .field("reasoning_effort", &self.reasoning_effort)
            .field("max_output_tokens", &self.max_output_tokens)
            .finish()
    }
}

impl ProfileTunedAiProvider {
    pub fn apply_profile_controls(&self, mut req: AiCompletionRequest) -> AiCompletionRequest {
        if req.reasoning_effort.is_none() {
            req.reasoning_effort = self.reasoning_effort;
        }
        if let Some(max_tok) = self.max_output_tokens {
            let profile_cap =
                max_tok.clamp(MIN_MODEL_MAX_OUTPUT_TOKENS, MAX_MODEL_MAX_OUTPUT_TOKENS);
            req.max_output_tokens = if req.max_output_tokens == 0 {
                profile_cap
            } else {
                req.max_output_tokens.min(profile_cap)
            };
        }
        req
    }
}

impl AiProviderPort for ProfileTunedAiProvider {
    fn provider_id(&self) -> &str {
        self.inner.provider_id()
    }

    fn is_deterministic_offline(&self) -> bool {
        self.inner.is_deterministic_offline()
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        let mut caps = self.inner.capabilities();
        if let Some(max_tok) = self.max_output_tokens {
            let profile_cap =
                max_tok.clamp(MIN_MODEL_MAX_OUTPUT_TOKENS, MAX_MODEL_MAX_OUTPUT_TOKENS);
            caps.max_output_tokens = caps.max_output_tokens.min(profile_cap);
        }
        caps
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        self.inner
            .complete(self.apply_profile_controls(request), hooks, cancel)
    }
}

/// Wraps an `AiProviderPort` with per-profile `reasoning_effort` and `max_output_tokens` tuning
/// when either control is configured (`ReasoningEffort::Auto` is treated as unset).
pub fn wrap_profile_tuned_provider(
    inner: Arc<dyn AiProviderPort>,
    reasoning_effort: Option<ReasoningEffort>,
    max_output_tokens: Option<u32>,
) -> Arc<dyn AiProviderPort> {
    let effort = reasoning_effort.filter(|e| *e != ReasoningEffort::Auto);
    if effort.is_none() && max_output_tokens.is_none() {
        return inner;
    }
    Arc::new(ProfileTunedAiProvider {
        inner,
        reasoning_effort: effort,
        max_output_tokens,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::task::{Context, Poll, Waker};

    use p2a_ports::{AiDeltaSink, NetworkState, NeverCancelled, TokenUsage};

    use super::*;

    struct StubProvider {
        recorded: Mutex<Vec<AiCompletionRequest>>,
    }

    impl StubProvider {
        fn new() -> Self {
            Self {
                recorded: Mutex::new(Vec::new()),
            }
        }
    }

    impl AiProviderPort for StubProvider {
        fn provider_id(&self) -> &str {
            "stub"
        }

        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "stub".to_string(),
                model_id: "stub-1".to_string(),
                supports_structured_json: true,
                supports_vision: false,
                supports_tool_calls: false,
                supports_streaming: true,
                max_context_bytes: 32_768,
                max_output_tokens: 4096,
                network_state: NetworkState::LocalOnly,
                data_residency: "local".to_string(),
            }
        }

        fn complete<'a>(
            &'a self,
            request: AiCompletionRequest,
            hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            Box::pin(async move {
                let req_id = request.request_id.clone();
                if let Ok(mut g) = self.recorded.lock() {
                    g.push(request);
                }
                let delta = "{\"ok\":true}";
                if let Some(sink) = hooks.delta_sink {
                    sink.on_delta(delta);
                }
                Ok(AiCompletionResponse {
                    request_id: req_id,
                    content: delta.to_string(),
                    usage: TokenUsage::default(),
                    provider_id: "stub".to_string(),
                    model_id: "stub-1".to_string(),
                })
            })
        }
    }

    #[test]
    fn profile_tuned_provider_clamps_output_tokens_without_inflating_budget() {
        let wrapper = ProfileTunedAiProvider {
            inner: Arc::new(StubProvider::new()),
            reasoning_effort: Some(ReasoningEffort::Medium),
            max_output_tokens: Some(16_384),
        };
        let tuned_low = wrapper.apply_profile_controls(AiCompletionRequest {
            max_output_tokens: 4096,
            ..Default::default()
        });
        assert_eq!(tuned_low.max_output_tokens, 4096);
        assert_eq!(tuned_low.reasoning_effort, Some(ReasoningEffort::Medium));

        let tuned_high = wrapper.apply_profile_controls(AiCompletionRequest {
            max_output_tokens: 32_768,
            ..Default::default()
        });
        assert_eq!(tuned_high.max_output_tokens, 16_384);

        let tuned_tiny = wrapper.apply_profile_controls(AiCompletionRequest {
            max_output_tokens: 0,
            ..Default::default()
        });
        assert_eq!(tuned_tiny.max_output_tokens, 16_384);
    }

    #[test]
    fn wrap_profile_tuned_provider_forwards_streaming_deltas_and_caps_capabilities(
    ) -> Result<(), PortError> {
        struct RecordingDeltaSink(Mutex<Vec<String>>);
        impl AiDeltaSink for RecordingDeltaSink {
            fn on_delta(&self, delta: &str) {
                if let Ok(mut guard) = self.0.lock() {
                    guard.push(delta.to_string());
                }
            }
        }

        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);

        let inner = Arc::new(StubProvider::new());
        let tuned =
            wrap_profile_tuned_provider(inner.clone(), Some(ReasoningEffort::High), Some(32_768));
        assert_eq!(tuned.capabilities().max_output_tokens, 4096);

        let sink = Arc::new(RecordingDeltaSink(Mutex::new(Vec::new())));
        let mut fut = tuned.complete(
            AiCompletionRequest {
                request_id: "req-stream-1".to_string(),
                max_output_tokens: 0,
                ..Default::default()
            },
            AiExecutionHooks {
                observer: None,
                delta_sink: Some(sink.clone()),
                require_streaming: true,
            },
            &NeverCancelled,
        );
        let resp = match fut.as_mut().poll(&mut cx) {
            Poll::Ready(out) => out?,
            Poll::Pending => return Err(PortError::not_supported("unexpected pending future")),
        };
        let chunks = sink.0.lock().map(|g| g.clone()).unwrap_or_default();
        assert_eq!(chunks.concat(), resp.content);

        let recorded = inner.recorded.lock().map(|mut g| g.pop()).ok().flatten();
        assert_eq!(
            recorded.as_ref().and_then(|r| r.reasoning_effort),
            Some(ReasoningEffort::High)
        );
        assert_eq!(recorded.map(|r| r.max_output_tokens), Some(32_768));
        Ok(())
    }
}
