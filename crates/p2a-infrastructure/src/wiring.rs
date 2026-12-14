//! Internal composition helpers and [`InfraError`] used by [`crate::AppContainer`]
//! and outbound port adapters (`AGENTS.md` §16.0).

use std::path::Path;
use std::sync::Arc;

use p2a_adapters::ai::{AnthropicCompatibleAdapter, OpenAiCompatibleAdapter};
use p2a_adapters::{
    AiHttpConfig, BedrockAdapter, GeminiAdapter, MiniStackDiscoveryAdapter, MockAiAdapter,
    MockCloudDiscoveryAdapter, OllamaAdapter, OpenAiAdapter,
};
use p2a_persistence::PersistenceError;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiDeltaSink, AiProviderCapabilities, AiProviderPort,
    AiRetryObserver, BoxFuture, CancellationCheck, CloudDiscoveryPort, PortError, ReasoningEffort,
    SecretStore,
};
use p2a_security::{
    EnvSecretStore, KeyringSecretStore, LayeredSecretStore, OutboundNetPolicy, SecurityError,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum InfraError {
    #[error("persistence initialization failed: {0}")]
    Persistence(#[from] PersistenceError),

    #[error("catalog initialization failed: {0}")]
    Catalog(String),

    #[error("security initialization failed: {0}")]
    Security(#[from] SecurityError),

    #[error("port error: {0}")]
    Port(#[from] PortError),
}

/// Builds the default production `SecretStore` layering OS Keyring -> Environment Variables.
pub(crate) fn build_default_secret_store() -> Arc<dyn SecretStore> {
    Arc::new(LayeredSecretStore::new(vec![
        Box::new(KeyringSecretStore::new()),
        Box::new(EnvSecretStore::default()),
    ]))
}

/// Extended internal composition factory with an optional explicit `OutboundNetPolicy` override
/// (e.g., `OutboundNetPolicy::for_loopback_test(port)` for offline loopback contract tests).
pub(crate) fn build_ai_provider_extended_with_policy(
    provider: &str,
    model: Option<String>,
    ollama_endpoint: Option<String>,
    custom_base_url: Option<String>,
    aws_region: Option<String>,
    secret_store: Arc<dyn SecretStore>,
    policy_override: Option<OutboundNetPolicy>,
) -> Result<Box<dyn AiProviderPort>, PortError> {
    let cfg = AiHttpConfig::default();
    match provider.trim().to_ascii_lowercase().as_str() {
        "openai" => {
            let adapter = OpenAiAdapter::new(secret_store, model, cfg)?;
            let adapter = match policy_override {
                Some(policy) => adapter.with_policy(policy),
                None => adapter,
            };
            Ok(Box::new(adapter))
        }
        "gemini" => {
            let adapter = GeminiAdapter::new(secret_store, model, cfg)?;
            let adapter = match policy_override {
                Some(policy) => adapter.with_policy(policy),
                None => adapter,
            };
            Ok(Box::new(adapter))
        }
        "ollama" => {
            let adapter = OllamaAdapter::new(ollama_endpoint, model, cfg)?;
            let adapter = match policy_override {
                Some(policy) => adapter.with_policy(policy),
                None => adapter,
            };
            Ok(Box::new(adapter))
        }
        "openai_compatible" => match policy_override {
            Some(policy) => Ok(Box::new(OpenAiCompatibleAdapter::new_with_policy(
                secret_store,
                custom_base_url,
                model,
                cfg,
                policy,
            )?)),
            None => Ok(Box::new(OpenAiCompatibleAdapter::new(
                secret_store,
                custom_base_url,
                model,
                cfg,
            )?)),
        },
        "anthropic_compatible" => match policy_override {
            Some(policy) => Ok(Box::new(AnthropicCompatibleAdapter::new_with_policy(
                secret_store,
                custom_base_url,
                model,
                cfg,
                policy,
            )?)),
            None => Ok(Box::new(AnthropicCompatibleAdapter::new(
                secret_store,
                custom_base_url,
                model,
                cfg,
            )?)),
        },
        "bedrock" => {
            let region = aws_region
                .or_else(|| std::env::var("AWS_REGION").ok())
                .unwrap_or_else(|| "us-east-1".to_string());
            let adapter = BedrockAdapter::new(region, model, secret_store);
            let adapter = match policy_override {
                Some(policy) => adapter.with_net_policy(policy),
                None => adapter,
            };
            Ok(Box::new(adapter))
        }
        "mock" | "" => Ok(Box::new(MockAiAdapter::deterministic_offline())),
        other => Err(PortError::not_supported(format!(
            "unsupported AI provider '{other}'; expected mock | openai | gemini | ollama | bedrock | openai_compatible | anthropic_compatible"
        ))),
    }
}

/// Internal composition factory for `CloudDiscoveryPort` supporting optional AWS profile
/// and outbound SSRF policy override (`T4.1`, `R17-C3`).
pub(crate) fn build_cloud_discovery_by_target_with_profile(
    target: &str,
    region: &str,
    profile: Option<String>,
    ministack_endpoint: Option<&str>,
    policy_override: Option<OutboundNetPolicy>,
) -> Result<Box<dyn CloudDiscoveryPort>, PortError> {
    match target.trim().to_ascii_lowercase().as_str() {
        "aws" | "aws-live" => {
            #[cfg(feature = "aws-live")]
            {
                let mut cfg = p2a_adapters::AwsLiveConfig::new(region, profile);
                if let Some(policy) = policy_override {
                    cfg = cfg.with_net_policy(policy);
                }
                Ok(Box::new(p2a_adapters::AwsLiveDiscoveryAdapter::new(cfg)))
            }
            #[cfg(not(feature = "aws-live"))]
            {
                let _ = (profile, policy_override);
                Err(PortError::not_supported(
                    "live AWS discovery requires compiling with `--features aws-live`",
                ))
            }
        }
        "ministack" => Ok(Box::new(MockCloudDiscoveryAdapter::sample_ministack(
            region,
        ))),
        "ministack-live" => {
            let endpoint = ministack_endpoint.unwrap_or("http://127.0.0.1:4566");
            let adapter = match policy_override {
                Some(policy) => MiniStackDiscoveryAdapter::new_with_policy(endpoint, policy),
                None => MiniStackDiscoveryAdapter::new(endpoint),
            };
            Ok(Box::new(adapter))
        }
        "mock" | "aws-mock" | "" => Ok(Box::new(MockCloudDiscoveryAdapter::sample_aws(region))),
        other => Err(PortError::not_supported(format!(
            "unsupported discovery target '{other}'; expected aws | mock | ministack | ministack-live"
        ))),
    }
}

/// Thin `AiProviderPort` wrapper injecting per-profile `reasoning_effort` and `max_output_tokens`
/// across all AI pipelines without modifying `SemanticHealConfig` or `PromptBuildInput` (`Wave U8 / P1-4`).
struct ProfileTunedAiProvider {
    inner: Arc<dyn AiProviderPort>,
    reasoning_effort: Option<ReasoningEffort>,
    max_output_tokens: Option<u32>,
}

impl ProfileTunedAiProvider {
    fn apply_profile_controls(&self, mut req: AiCompletionRequest) -> AiCompletionRequest {
        if req.reasoning_effort.is_none() {
            req.reasoning_effort = self.reasoning_effort;
        }
        if let Some(max_tok) = self.max_output_tokens {
            let profile_cap = max_tok.clamp(512, 65_536);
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

    fn capabilities(&self) -> AiProviderCapabilities {
        let mut caps = self.inner.capabilities();
        if let Some(max_tok) = self.max_output_tokens {
            caps.max_output_tokens = caps.max_output_tokens.min(max_tok.clamp(512, 65_536));
        }
        caps
    }

    fn complete_structured<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        self.inner
            .complete_structured(self.apply_profile_controls(request), cancel)
    }

    fn complete_structured_with_observer<'a>(
        &'a self,
        request: AiCompletionRequest,
        cancel: &'a dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        self.inner.complete_structured_with_observer(
            self.apply_profile_controls(request),
            cancel,
            observer,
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
            self.apply_profile_controls(request),
            cancel,
            observer,
            delta_sink,
        )
    }
}

pub(crate) fn wrap_profile_tuned_provider(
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

/// Internal composition factory for optional sandboxed `terraform validate -json` CLI validator (`ECA-3`).
pub(crate) fn build_iac_cli_validator(
    binary_path: &Path,
) -> Result<Box<dyn p2a_ports::IacCliValidatorPort>, PortError> {
    Ok(Box::new(p2a_adapters::SandboxedIacCliValidator::new(
        binary_path,
    )?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_tuned_provider_clamps_output_tokens_without_inflating_budget() {
        let wrapper = ProfileTunedAiProvider {
            inner: Arc::new(MockAiAdapter::deterministic_offline()),
            reasoning_effort: Some(ReasoningEffort::Medium),
            max_output_tokens: Some(16_384),
        };
        let low_budget_req = AiCompletionRequest {
            max_output_tokens: 4096,
            ..Default::default()
        };
        let tuned_low = wrapper.apply_profile_controls(low_budget_req);
        assert_eq!(tuned_low.max_output_tokens, 4096);
        assert_eq!(tuned_low.reasoning_effort, Some(ReasoningEffort::Medium));

        let high_budget_req = AiCompletionRequest {
            max_output_tokens: 32_768,
            ..Default::default()
        };
        let tuned_high = wrapper.apply_profile_controls(high_budget_req);
        assert_eq!(tuned_high.max_output_tokens, 16_384);
    }

    #[test]
    fn wrap_profile_tuned_provider_forwards_streaming_deltas_and_caps_capabilities() {
        use std::sync::Mutex;
        use std::task::{Context, Poll, Waker};

        use p2a_ports::{NetworkState, NeverCancelled, TokenUsage};

        struct RecordingDeltaSink(Mutex<Vec<String>>);
        impl AiDeltaSink for RecordingDeltaSink {
            fn on_delta(&self, delta: &str) {
                if let Ok(mut guard) = self.0.lock() {
                    guard.push(delta.to_string());
                }
            }
        }

        struct FakeStreamingProvider {
            inner_cap: u32,
            seen_req: Mutex<Option<AiCompletionRequest>>,
        }
        impl AiProviderPort for FakeStreamingProvider {
            fn provider_id(&self) -> &str {
                "fake-streaming"
            }
            fn capabilities(&self) -> AiProviderCapabilities {
                AiProviderCapabilities {
                    provider_id: "fake-streaming".to_string(),
                    model_id: "fake-m".to_string(),
                    supports_structured_json: true,
                    supports_vision: false,
                    supports_tool_calls: false,
                    max_context_bytes: 32_768,
                    max_output_tokens: self.inner_cap,
                    network_state: NetworkState::LocalOnly,
                    data_residency: "local".to_string(),
                }
            }
            fn complete_structured<'a>(
                &'a self,
                _request: AiCompletionRequest,
                _cancel: &'a dyn CancellationCheck,
            ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
                Box::pin(async {
                    Err(PortError::not_supported(
                        "non-streaming path must not be called",
                    ))
                })
            }
            fn complete_structured_streaming<'a>(
                &'a self,
                request: AiCompletionRequest,
                _cancel: &'a dyn CancellationCheck,
                _observer: Option<Arc<dyn AiRetryObserver>>,
                delta_sink: Option<Arc<dyn AiDeltaSink>>,
            ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
                Box::pin(async move {
                    if let Ok(mut guard) = self.seen_req.lock() {
                        *guard = Some(request.clone());
                    }
                    if let Some(sink) = delta_sink {
                        sink.on_delta("{\"hello\":");
                        sink.on_delta("\"world\"}");
                    }
                    Ok(AiCompletionResponse {
                        provider_id: "fake-streaming".to_string(),
                        model_id: "fake-m".to_string(),
                        request_id: request.request_id,
                        content: "{\"hello\":\"world\"}".to_string(),
                        usage: TokenUsage::default(),
                    })
                })
            }
        }

        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);

        let inner = Arc::new(FakeStreamingProvider {
            inner_cap: 8192,
            seen_req: Mutex::new(None),
        });
        let tuned =
            wrap_profile_tuned_provider(inner.clone(), Some(ReasoningEffort::High), Some(32_768));
        // Capability must be min(inner=8192, profile=32768) == 8192 (never inflated).
        assert_eq!(tuned.capabilities().max_output_tokens, 8192);

        let sink = Arc::new(RecordingDeltaSink(Mutex::new(Vec::new())));
        let mut fut = tuned.complete_structured_streaming(
            AiCompletionRequest {
                request_id: "req-stream-1".to_string(),
                max_output_tokens: 0,
                ..Default::default()
            },
            &NeverCancelled,
            None,
            Some(sink.clone()),
        );
        let res = match fut.as_mut().poll(&mut cx) {
            Poll::Ready(out) => out,
            Poll::Pending => Err(PortError::not_supported("unexpected pending future")),
        };
        assert!(res.is_ok(), "streaming call failed: {res:?}");
        let chunks = sink.0.lock().map(|g| g.clone()).unwrap_or_default();
        assert_eq!(chunks, vec!["{\"hello\":", "\"world\"}"]);

        let recorded = inner.seen_req.lock().ok().and_then(|g| g.clone());
        assert_eq!(
            recorded.as_ref().and_then(|r| r.reasoning_effort),
            Some(ReasoningEffort::High)
        );
        assert_eq!(recorded.map(|r| r.max_output_tokens), Some(32_768));
    }
}
