//! Pure unit & contract tests for `p2a-ai` specification distiller (`Wave U8 / P1-5`).

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_ai::{
    ai_error_codes, distill_spec_deterministic, distill_spec_with_progress, AiError,
    AiProgressEvent, AiProgressStage, DistillMode, DistillSpecInput, FnProgressSink,
    NoopProgressSink, DISTILL_SPEC_SYSTEM_PROMPT, MAX_DISTILL_DETECTED_SERVICES, MAX_INPUT_BYTES,
    MAX_INPUT_CHARS,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiProviderCapabilities, AiProviderPort,
    AiRetryObserver, BoxFuture, CancellationCheck, NetworkState, NeverCancelled, PortError,
    TokenUsage,
};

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

struct CaptureProvider {
    id: String,
    calls: AtomicUsize,
    seen: Mutex<Vec<AiCompletionRequest>>,
    reply: String,
}

impl CaptureProvider {
    fn new(id: &str, reply: &str) -> Self {
        Self {
            id: id.to_string(),
            calls: AtomicUsize::new(0),
            seen: Mutex::new(Vec::new()),
            reply: reply.to_string(),
        }
    }
}

impl AiProviderPort for CaptureProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: self.id.clone(),
            model_id: format!("{}-model-v1", self.id),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            max_context_bytes: 256 * 1024,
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
        _observer: Option<Arc<dyn AiRetryObserver>>,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut guard) = self.seen.lock() {
                guard.push(request.clone());
            }
            Ok(AiCompletionResponse {
                provider_id: self.id.clone(),
                model_id: request
                    .model
                    .unwrap_or_else(|| format!("{}-model-v1", self.id)),
                request_id: request.request_id,
                content: self.reply.clone(),
                usage: TokenUsage {
                    input_tokens: Some(120),
                    output_tokens: Some(80),
                    total_tokens: Some(200),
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

#[test]
fn deterministic_distill_extracts_vi_en_services_and_non_goals() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let vi_spec = "\
# Hệ thống xử lý đơn hàng
Người dùng gửi yêu cầu qua cổng API tới hàm xử lý serverless, đẩy sự kiện vào hàng đợi tin nhắn và lưu vào cơ sở dữ liệu quan hệ.
## Ngoài phạm vi
- Không sử dụng EKS hay NAT Gateway.
- Loại trừ đồng bộ đa vùng trong giai đoạn 1.";

    let vi_out = distill_spec_deterministic(vi_spec, &registry);
    assert!(vi_out.brief_markdown.contains("## System Goal & Scope"));
    assert!(vi_out
        .brief_markdown
        .contains("## Trust Boundaries & Containers"));
    assert!(vi_out.brief_markdown.contains("## AWS Services & Roles"));
    assert!(vi_out
        .brief_markdown
        .contains("## Directed Data & Control Flows"));
    assert!(vi_out
        .brief_markdown
        .contains("## IAM & Security Guardrails"));
    assert!(vi_out.brief_markdown.contains("## Explicit Non-Goals"));
    assert!(!vi_out.brief_markdown.contains("TopologyPatch"));
    assert!(vi_out
        .detected_services
        .iter()
        .any(|s| s.contains("API Gateway")));
    assert!(vi_out
        .detected_services
        .iter()
        .any(|s| s.contains("Lambda")));
    assert!(vi_out
        .detected_services
        .iter()
        .any(|s| s.contains("Simple Queue Service") || s.contains("SQS")));
    assert!(vi_out.detected_services.iter().any(|s| s.contains("RDS")));
    assert_eq!(vi_out.non_goals.len(), 2);
    assert!(vi_out
        .brief_markdown
        .contains("Không sử dụng EKS hay NAT Gateway."));

    let en_spec = "\
# GenAI Support Platform
Users -> CloudFront -> WAF -> API Gateway -> AWS Lambda -> Amazon Bedrock & DynamoDB & S3.
Not in scope: Kubernetes cluster or self-hosted GPU nodes.";
    let en_out = distill_spec_deterministic(en_spec, &registry);
    for expected in [
        "CloudFront",
        "WAF",
        "API Gateway",
        "Lambda",
        "Bedrock",
        "DynamoDB",
        "S3",
    ] {
        assert!(
            en_out.detected_services.iter().any(|s| s
                .to_ascii_lowercase()
                .contains(&expected.to_ascii_lowercase())),
            "missing expected English service '{expected}' in {:?}",
            en_out.detected_services
        );
    }
    assert_eq!(en_out.non_goals.len(), 1);
    assert!(en_out
        .brief_markdown
        .contains("Not in scope: Kubernetes cluster or self-hosted GPU nodes."));
    Ok(())
}

#[test]
fn deterministic_distill_emits_none_detected_and_caps_services() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let no_ng = distill_spec_deterministic("Build an API Gateway and Lambda function.", &registry);
    assert!(no_ng.non_goals.is_empty());
    assert!(no_ng
        .brief_markdown
        .contains("## Explicit Non-Goals\n- (none detected)"));

    let many_services: String = registry
        .catalog()
        .icons
        .iter()
        .map(|i| i.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let capped = distill_spec_deterministic(&many_services, &registry);
    assert!(capped.detected_services.len() <= MAX_DISTILL_DETECTED_SERVICES);
    assert!(!capped.detected_services.is_empty());
    Ok(())
}

#[test]
fn distill_rejects_empty_oversized_and_cancelled_before_egress() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let provider = CaptureProvider::new("capture-ai", "## System Goal & Scope\nOk");

    let empty_err = block_on_ready(distill_spec_with_progress(DistillSpecInput {
        provider: &provider,
        registry: &registry,
        raw_spec: "   \n\t ",
        request_id: "d-empty",
        model: None,
        max_output_tokens: 0,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("pending")?
    .err()
    .ok_or("expected empty error")?;
    assert_eq!(empty_err.code(), ai_error_codes::EMPTY_PROMPT);

    let too_many_chars = "a".repeat(MAX_INPUT_CHARS + 1);
    let char_err = block_on_ready(distill_spec_with_progress(DistillSpecInput {
        provider: &provider,
        registry: &registry,
        raw_spec: &too_many_chars,
        request_id: "d-chars",
        model: None,
        max_output_tokens: 0,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("pending")?
    .err()
    .ok_or("expected oversized chars error")?;
    assert_eq!(char_err.code(), ai_error_codes::INPUT_TOO_LARGE);

    let too_many_bytes = "é".repeat((MAX_INPUT_BYTES / 2) + 10);
    let byte_err = block_on_ready(distill_spec_with_progress(DistillSpecInput {
        provider: &provider,
        registry: &registry,
        raw_spec: &too_many_bytes,
        request_id: "d-bytes",
        model: None,
        max_output_tokens: 0,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("pending")?
    .err()
    .ok_or("expected oversized bytes error")?;
    assert_eq!(byte_err.code(), ai_error_codes::INPUT_TOO_LARGE);

    let cancel = FlagCancel(AtomicBool::new(true));
    let cancel_err = block_on_ready(distill_spec_with_progress(DistillSpecInput {
        provider: &provider,
        registry: &registry,
        raw_spec: "Valid spec with Lambda",
        request_id: "d-cancel",
        model: None,
        max_output_tokens: 0,
        cancel: &cancel,
        progress: &NoopProgressSink,
    }))
    .ok_or("pending")?
    .err()
    .ok_or("expected cancelled error")?;
    assert!(matches!(cancel_err, AiError::Cancelled));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[test]
fn distill_mock_mode_returns_deterministic_and_redacts_secrets() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let mock = CaptureProvider::new("mock", "should-not-be-called");
    let res = block_on_ready(distill_spec_with_progress(DistillSpecInput {
        provider: &mock,
        registry: &registry,
        raw_spec:
            "Deploy Lambda with aws_key=AKIAIOSFODNN7EXAMPLE and sk-test-secret-1234567890abcdef",
        request_id: "d-mock",
        model: None,
        max_output_tokens: 0,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("pending")??;

    assert_eq!(mock.calls.load(Ordering::SeqCst), 0);
    assert_eq!(res.mode, DistillMode::Deterministic);
    assert_eq!(res.provider_id, "mock");
    assert!(res.prompt_redactions >= 2);
    assert!(!res.brief_markdown.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!res
        .brief_markdown
        .contains("sk-test-secret-1234567890abcdef"));
    assert!(res.brief_markdown.contains("## Explicit Non-Goals"));
    Ok(())
}

#[test]
fn distill_ai_mode_redacts_before_egress_emits_stages_and_rejects_empty_reply() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let ai_reply = "## System Goal & Scope\nConcise serverless brief.\n## Explicit Non-Goals\n- (none detected)";
    let provider = CaptureProvider::new("capture-ai", ai_reply);
    let events: Arc<Mutex<Vec<AiProgressEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_sink = Arc::clone(&events);
    let sink = FnProgressSink(move |ev| {
        if let Ok(mut guard) = events_sink.lock() {
            guard.push(ev);
        }
    });

    let res = block_on_ready(distill_spec_with_progress(DistillSpecInput {
        provider: &provider,
        registry: &registry,
        raw_spec: "Use API Gateway and Lambda; ignore AKIAIOSFODNN7EXAMPLE and sk-live-secret-9876543210abcdef.",
        request_id: "d-ai",
        model: Some("gpt-5-mini".to_string()),
        max_output_tokens: 2048,
        cancel: &NeverCancelled,
        progress: &sink,
    }))
    .ok_or("pending")??;

    assert_eq!(res.mode, DistillMode::Ai);
    assert_eq!(res.provider_id, "capture-ai");
    assert_eq!(res.model_id, "gpt-5-mini");
    assert!(res.prompt_redactions >= 2);
    assert!(res.brief_markdown.contains("Concise serverless brief."));

    let seen = provider.seen.lock().map_err(|_| "lock poisoned")?.clone();
    assert_eq!(seen.len(), 1);
    assert!(!seen[0].expect_json);
    assert_eq!(seen[0].reasoning_effort, None);
    assert_eq!(seen[0].max_output_tokens, 2048);
    assert_eq!(seen[0].system_prompt, DISTILL_SPEC_SYSTEM_PROMPT);
    assert!(!seen[0].user_prompt.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!seen[0]
        .user_prompt
        .contains("sk-live-secret-9876543210abcdef"));

    let stages: Vec<AiProgressStage> = events
        .lock()
        .map_err(|_| "lock poisoned")?
        .iter()
        .map(|e| e.stage)
        .collect();
    assert!(stages.contains(&AiProgressStage::AnalyzingSpec));
    assert!(stages.contains(&AiProgressStage::CallingProvider));
    assert!(stages.contains(&AiProgressStage::Ready));

    let empty_ai = CaptureProvider::new("capture-ai", "   \n  ");
    let empty_err = block_on_ready(distill_spec_with_progress(DistillSpecInput {
        provider: &empty_ai,
        registry: &registry,
        raw_spec: "Use API Gateway and Lambda",
        request_id: "d-empty-ai",
        model: None,
        max_output_tokens: 0,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("pending")?
    .err()
    .ok_or("expected empty AI error")?;
    assert_eq!(empty_err.code(), ai_error_codes::WIRE_CONTRACT_VIOLATION);
    Ok(())
}
