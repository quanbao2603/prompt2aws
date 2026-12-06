//! Pure tests for `AiArchitectureService::ask_question_with_progress` (`WL-4`).

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_ai::{
    AiProgressEvent, AiProgressStage, FnProgressSink, NoopProgressSink, AI_PROGRESS_SCHEMA_VERSION,
};
use p2a_application::{
    AiArchitectureService, ApplicationError, AskArchitectureRequest, DefaultApprovalPolicy,
    MAX_ASK_CONTEXT_BYTES, MAX_ASK_PROMPT_BYTES,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities, AiProviderPort,
    AiRetryAttemptEvent, AiRetryObserver, BoxFuture, CancellationCheck, NetworkState,
    NeverCancelled, PortError, TokenUsage,
};
use p2a_schema::{fingerprint_full, parse_yaml};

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

struct MockAskProvider {
    calls: AtomicUsize,
    seen_requests: Mutex<Vec<AiCompletionRequest>>,
    emit_retry: bool,
    answer: String,
}

impl MockAskProvider {
    fn new(answer: &str, emit_retry: bool) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            seen_requests: Mutex::new(Vec::new()),
            emit_retry,
            answer: answer.to_string(),
        }
    }
}

impl AiProviderPort for MockAskProvider {
    fn provider_id(&self) -> &str {
        "ask-mock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "ask-mock".to_string(),
            model_id: "mock-ask-1".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            max_context_bytes: 128 * 1024,
            max_output_tokens: 4096,
            network_state: NetworkState::LocalOnly,
            data_residency: "local".to_string(),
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
        cancel: &'a dyn CancellationCheck,
        observer: Option<Arc<dyn AiRetryObserver>>,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut guard) = self.seen_requests.lock() {
                guard.push(request.clone());
            }
            if self.emit_retry {
                if let Some(obs) = observer.as_ref() {
                    obs.on_retry(&AiRetryAttemptEvent {
                        attempt: 1,
                        max_attempts: 5,
                        status_code: Some(503),
                        delay_ms: 250,
                        retryable: true,
                        message: "ask-mock HTTP 503 (attempt 1/5); retrying in 250ms".to_string(),
                    });
                }
            }
            Ok(AiCompletionResponse {
                provider_id: "ask-mock".to_string(),
                model_id: "mock-ask-1".to_string(),
                request_id: request.request_id,
                content: self.answer.clone(),
                usage: TokenUsage {
                    input_tokens: Some(42),
                    output_tokens: Some(18),
                    total_tokens: Some(60),
                },
            })
        })
    }
}

struct FlagCancel(AtomicBool);

impl CancellationCheck for FlagCancel {
    fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

fn base_ask_request(question: String) -> AskArchitectureRequest {
    AskArchitectureRequest {
        document_id: "aws-workload-discovery".to_string(),
        page_id: None,
        question,
        selected_nodes: Vec::new(),
        selected_containers: Vec::new(),
        request_id: "ask-req-1".to_string(),
        actor: p2a_ports::ApprovalActor::WebUser,
        model_profile_id: None,
        provider: None,
        model: None,
        max_output_tokens: 1024,
        max_context_bytes: MAX_ASK_CONTEXT_BYTES,
    }
}

#[test]
fn ask_rejects_oversized_and_blank_prompts_before_provider_call() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);
    let doc = parse_yaml(GOLDEN_AWS)?;
    let provider = MockAskProvider::new("unused", false);

    let blank_err = block_on_ready(svc.ask_question_with_progress(
        &provider,
        &doc,
        &base_ask_request("   \n\t ".to_string()),
        &NeverCancelled,
        &NoopProgressSink,
    ))
    .ok_or("future pending")?
    .err()
    .ok_or("expected blank error")?;
    assert_eq!(blank_err.error_code(), "INVALID_INPUT");

    let oversized = "x".repeat(MAX_ASK_PROMPT_BYTES + 1);
    let size_err = block_on_ready(svc.ask_question_with_progress(
        &provider,
        &doc,
        &base_ask_request(oversized),
        &NeverCancelled,
        &NoopProgressSink,
    ))
    .ok_or("future pending")?
    .err()
    .ok_or("expected oversized error")?;
    assert_eq!(size_err.error_code(), "INPUT_TOO_LARGE");
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[test]
fn ask_redacts_secrets_omits_coordinates_never_mutates_doc_and_streams_retries() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);
    let mut doc = parse_yaml(GOLDEN_AWS)?;
    if let Some(page) = doc.pages.first_mut() {
        if let Some(node) = page.topology.nodes.first_mut() {
            node.subtitle = Some("secret=AKIAIOSFODNN7EXAMPLE".to_string());
        }
    }
    let before_fp = fingerprint_full(&doc)?;
    let before_rev = doc.document_revision;

    let provider = MockAskProvider::new(
        "## Architecture Summary\nTraffic flows through ALB to ECS.",
        true,
    );
    let events: Arc<Mutex<Vec<AiProgressEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_sink = Arc::clone(&events);
    let sink = FnProgressSink(move |ev| {
        if let Ok(mut guard) = events_sink.lock() {
            guard.push(ev);
        }
    });

    let resp = block_on_ready(svc.ask_question_with_progress(
        &provider,
        &doc,
        &base_ask_request("Explain ingress using key sk-ask-secret-1234567890abcdef".to_string()),
        &NeverCancelled,
        &sink,
    ))
    .ok_or("future pending")??;

    assert_eq!(resp.provider_id, "ask-mock");
    assert_eq!(resp.model_id, "mock-ask-1");
    assert!(resp.prompt_redactions >= 2);
    assert!(resp.answer_markdown.contains("Architecture Summary"));

    // Document revision & full fingerprint remain completely untouched.
    assert_eq!(doc.document_revision, before_rev);
    assert_eq!(fingerprint_full(&doc)?, before_fp);

    // Outbound prompt has expect_json = false, zero secrets, and zero layout coordinates.
    let seen = provider
        .seen_requests
        .lock()
        .map_err(|_| "lock poisoned")?
        .clone();
    assert_eq!(seen.len(), 1);
    assert!(!seen[0].expect_json);
    assert!(!seen[0]
        .user_prompt
        .contains("sk-ask-secret-1234567890abcdef"));
    assert!(!seen[0].user_prompt.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!seen[0].user_prompt.contains("layout_overrides"));
    assert!(!seen[0].user_prompt.contains("waypoints"));

    // Retry event bridged cleanly with schema_version = 1.
    let captured = events.lock().map_err(|_| "lock poisoned")?.clone();
    let retries: Vec<&AiProgressEvent> = captured
        .iter()
        .filter(|e| e.stage == AiProgressStage::RetryingProvider)
        .collect();
    assert_eq!(retries.len(), 1);
    assert_eq!(retries[0].schema_version, AI_PROGRESS_SCHEMA_VERSION);
    assert_eq!(retries[0].retry.as_ref().map(|r| r.attempt), Some(1));
    Ok(())
}

#[test]
fn ask_respects_page_not_found_and_cancellation() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let policy = DefaultApprovalPolicy;
    let svc = AiArchitectureService::new(&registry, &policy);
    let doc = parse_yaml(GOLDEN_AWS)?;
    let provider = MockAskProvider::new("ok", false);

    let mut req = base_ask_request("What is in this page?".to_string());
    req.page_id = Some("nonexistent_page".to_string());
    let missing = block_on_ready(svc.ask_question_with_progress(
        &provider,
        &doc,
        &req,
        &NeverCancelled,
        &NoopProgressSink,
    ))
    .ok_or("future pending")?;
    assert!(matches!(
        missing,
        Err(ApplicationError::PageNotFound { .. })
    ));

    let cancel = FlagCancel(AtomicBool::new(true));
    let cancelled = block_on_ready(svc.ask_question_with_progress(
        &provider,
        &doc,
        &base_ask_request("What is in this page?".to_string()),
        &cancel,
        &NoopProgressSink,
    ))
    .ok_or("future pending")?;
    assert!(matches!(cancelled, Err(ApplicationError::Ai(_))));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    Ok(())
}
