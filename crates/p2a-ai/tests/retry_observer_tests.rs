//! Tests that `p2a-ai` bridges `AiRetryObserver` events into `AiProgressStage::RetryingProvider`
//! (`schema_version = 1`, `retry = Some(...)`, redacted message) during bounded healing (`WL-4`).

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_ai::{
    run_semantic_healing_request, AiProgressEvent, AiProgressStage, FnProgressSink,
    SemanticHealConfig, SemanticHealRequest, SemanticHealStatus, AI_PROGRESS_SCHEMA_VERSION,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities, AiProviderPort,
    AiRetryAttemptEvent, AiRetryObserver, BoxFuture, CancellationCheck, NetworkState,
    NeverCancelled, PortError, TokenUsage,
};
use p2a_schema::{parse_yaml, AiSelection};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn block_on_ready<F: Future>(fut: F) -> Option<F::Output> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Some(out),
        Poll::Pending => None,
    }
}

struct RetryEmittingProvider {
    valid_patch_json: String,
}

impl AiProviderPort for RetryEmittingProvider {
    fn provider_id(&self) -> &str {
        "retry-mock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "retry-mock".to_string(),
            model_id: "mock-model".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            max_context_bytes: 64 * 1024,
            max_output_tokens: 4096,
            network_state: NetworkState::LocalOnly,
            data_residency: "local-test".to_string(),
        }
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
        _cancel: &'a dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        let content = self.valid_patch_json.clone();
        Box::pin(async move {
            if let Some(obs) = observer.as_ref() {
                obs.on_retry(&AiRetryAttemptEvent {
                    attempt: 1,
                    max_attempts: 5,
                    status_code: Some(503),
                    delay_ms: 500,
                    retryable: true,
                    message: "retry-mock HTTP 503 (attempt 1/5); secret sk-test-secret-1234567890abcd; retrying in 500ms".to_string(),
                });
                obs.on_retry(&AiRetryAttemptEvent {
                    attempt: 2,
                    max_attempts: 5,
                    status_code: Some(429),
                    delay_ms: 1000,
                    retryable: true,
                    message: "retry-mock HTTP 429 (attempt 2/5); retrying in 1000ms".to_string(),
                });
            }
            Ok(AiCompletionResponse {
                provider_id: "retry-mock".to_string(),
                model_id: "mock-model".to_string(),
                request_id: request.request_id,
                content,
                usage: TokenUsage {
                    input_tokens: Some(10),
                    output_tokens: Some(20),
                    total_tokens: Some(30),
                },
            })
        })
    }
}

#[test]
fn healing_bridges_provider_retries_to_redacted_retrying_provider_progress() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let doc = parse_yaml(GOLDEN_AWS)?;
    let page_id = doc
        .pages
        .first()
        .map(|p| p.id.clone())
        .ok_or("missing page")?;
    let fp = p2a_schema::fingerprint_topology(&doc)?;

    let valid_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": page_id,
        "base_topology_fingerprint": fp,
        "summary": "Add SNS notification topic",
        "source": { "actor": "ai", "provider": "retry-mock", "request_id": "req-retry-heal-1" },
        "operations": [{
            "op": "add_node",
            "node": {
                "id": "n_sns_alert",
                "kind": "service",
                "label": "Alerts SNS",
                "catalog_ref": {
                    "catalog_id": "aws-official",
                    "entry_id": "service:application-integration:amazon-simple-notification-service",
                    "kind": "service",
                    "category": "application-integration",
                    "slug": "amazon-simple-notification-service"
                }
            }
        }]
    })
    .to_string();

    let provider = RetryEmittingProvider {
        valid_patch_json: valid_patch,
    };
    let events: Arc<Mutex<Vec<AiProgressEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_sink = Arc::clone(&events);
    let sink = FnProgressSink(move |ev| {
        if let Ok(mut guard) = events_sink.lock() {
            guard.push(ev);
        }
    });

    let cfg = SemanticHealConfig {
        max_heal_rounds: 2,
        ..Default::default()
    };
    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider,
        registry: &registry,
        base_doc: &doc,
        page_id: &page_id,
        user_prompt: "Add an SNS alerts topic",
        selection: AiSelection::default(),
        request_id: "req-retry-heal-1",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &sink,
    }))
    .ok_or("future remained pending")??;

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);

    let captured = events.lock().map_err(|_| "lock poisoned")?.clone();
    let retries: Vec<&AiProgressEvent> = captured
        .iter()
        .filter(|ev| ev.stage == AiProgressStage::RetryingProvider)
        .collect();
    assert_eq!(retries.len(), 2);
    for (idx, ev) in retries.iter().enumerate() {
        assert_eq!(ev.schema_version, AI_PROGRESS_SCHEMA_VERSION);
        assert_eq!(ev.request_id, "req-retry-heal-1");
        assert_eq!(ev.provider, "retry-mock");
        assert!(!ev.message.contains("sk-test-secret-1234567890abcd"));
        let detail = ev.retry.as_ref().ok_or("missing retry metadata")?;
        assert_eq!(detail.attempt, (idx + 1) as u8);
        assert_eq!(detail.max_attempts, 5);
        assert!(detail.retryable);
    }
    assert_eq!(
        retries[0].retry.as_ref().and_then(|r| r.status_code),
        Some(503)
    );
    assert_eq!(
        retries[1].retry.as_ref().and_then(|r| r.status_code),
        Some(429)
    );
    Ok(())
}
