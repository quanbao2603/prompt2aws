//! Read-only `DistillSpec` application use case (`Wave U8 / P1-5`).
//!
//! Pure core (zero OS, network, Tokio, workspace lease, or DB mutations).

use p2a_ai::{distill_spec_with_progress, AiProgressSink, DistillSpecInput};
use p2a_ports::{AiProviderPort, CancellationCheck};

use super::types::{DistillSpecRequest, DistillSpecResponse};
use super::AiArchitectureService;
use crate::ApplicationError;

impl<'a> AiArchitectureService<'a> {
    /// Distills a raw Vietnamese/English specification into a structured Markdown Architecture Brief
    /// read-only with bounded redaction and progress events.
    pub async fn distill_spec_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        req: &DistillSpecRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<DistillSpecResponse, ApplicationError> {
        let res = distill_spec_with_progress(DistillSpecInput {
            provider,
            registry: self.catalog,
            raw_spec: &req.prompt,
            request_id: &req.request_id,
            model: req.model.clone(),
            max_output_tokens: req.max_output_tokens,
            cancel,
            progress,
        })
        .await?;

        Ok(DistillSpecResponse {
            request_id: res.request_id,
            provider_id: res.provider_id,
            model_id: res.model_id,
            brief_markdown: res.brief_markdown,
            input_chars: res.input_chars,
            output_chars: res.output_chars,
            detected_services: res.detected_services,
            prompt_redactions: res.prompt_redactions,
            mode: res.mode,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll, Waker};

    use p2a_ai::{DistillMode, NoopProgressSink};
    use p2a_catalog::CatalogRegistry;
    use p2a_ports::{
        AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities, AiProviderPort,
        ApprovalActor, BoxFuture, CancellationCheck, NetworkState, NeverCancelled, PortError,
        TokenUsage,
    };

    use super::*;
    use crate::DefaultApprovalPolicy;

    struct MockOfflineProvider;

    impl AiProviderPort for MockOfflineProvider {
        fn provider_id(&self) -> &str {
            "mock"
        }

        fn is_deterministic_offline(&self) -> bool {
            true
        }

        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "mock".to_string(),
                model_id: "mock-semantic-v1".to_string(),
                supports_structured_json: true,
                supports_vision: false,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 256 * 1024,
                max_output_tokens: 4096,
                network_state: NetworkState::LocalOnly,
                data_residency: "local".to_string(),
            }
        }

        fn complete<'a>(
            &'a self,
            _request: AiCompletionRequest,
            _hooks: p2a_ports::AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            Box::pin(async {
                Ok(AiCompletionResponse {
                    provider_id: "mock".to_string(),
                    model_id: "mock-semantic-v1".to_string(),
                    request_id: String::new(),
                    content: String::new(),
                    usage: TokenUsage::default(),
                })
            })
        }
    }

    fn poll_ready<F: Future>(fut: F) -> Option<F::Output> {
        let mut cx = Context::from_waker(Waker::noop());
        let mut pinned = Box::pin(fut);
        match Pin::as_mut(&mut pinned).poll(&mut cx) {
            Poll::Ready(out) => Some(out),
            Poll::Pending => None,
        }
    }

    #[test]
    fn service_distill_spec_runs_read_only_deterministic_with_redaction() {
        let registry = CatalogRegistry::from_embedded()
            .ok()
            .unwrap_or_else(|| unreachable!());
        let policy = DefaultApprovalPolicy;
        let svc = AiArchitectureService::new(&registry, &policy);
        let req = DistillSpecRequest {
            prompt: "Use API Gateway + Lambda; secret AKIAIOSFODNN7EXAMPLE. Non-goal: no EKS."
                .to_string(),
            request_id: "app-distill-1".to_string(),
            actor: ApprovalActor::WebUser,
            model_profile_id: None,
            provider: None,
            model: None,
            max_output_tokens: 0,
        };
        let out = poll_ready(svc.distill_spec_with_progress(
            &MockOfflineProvider,
            &req,
            &NeverCancelled,
            &NoopProgressSink,
        ))
        .unwrap_or_else(|| unreachable!())
        .ok()
        .unwrap_or_else(|| unreachable!());

        assert_eq!(out.mode, DistillMode::Deterministic);
        assert!(out.prompt_redactions >= 1);
        assert!(!out.brief_markdown.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(out.brief_markdown.contains("## Explicit Non-Goals"));
    }
}
