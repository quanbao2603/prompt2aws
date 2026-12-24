//! Contract tests for `CORE-P2-1`: bounded `2..=3` concurrent page synthesis in `p2a-ai`.

use std::error::Error;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use p2a_ai::healer::{MonotonicBudgetTracker, SemanticHealConfig};
use p2a_ai::long_spec::analyzer::{analyze_spec, LongSpecMode};
use p2a_ai::long_spec::blueprint::{
    ArchitectureBlueprint, LongSpecProvenance, PlannedPage, RequirementPriority, SpecRequirement,
};
use p2a_ai::long_spec::planner::{synthesize_blueprint_pages, PlannerInput};
use p2a_ai::{AiError, NoopProgressSink};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProviderCapabilities,
    AiProviderPort, AtomicCancelFlag, BoxFuture, CancellationCheck, FixedClock, NetworkState,
    NeverCancelled, PortError, TokenUsage,
};
use serde_json::json;

type TestResult = Result<(), Box<dyn Error>>;

fn poll_to_completion<F: Future>(fut: F, max_polls: usize) -> Result<F::Output, Box<dyn Error>> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    for _ in 0..max_polls {
        if let Poll::Ready(out) = Pin::as_mut(&mut pinned).poll(&mut cx) {
            return Ok(out);
        }
    }
    Err("future did not complete within max_polls".into())
}

struct YieldOncePageProvider {
    in_flight: Arc<AtomicUsize>,
    max_in_flight: Arc<AtomicUsize>,
}

impl YieldOncePageProvider {
    fn new() -> Self {
        Self {
            in_flight: Arc::new(AtomicUsize::new(0)),
            max_in_flight: Arc::new(AtomicUsize::new(0)),
        }
    }
}

struct YieldOnceFuture {
    yielded: bool,
    request: AiCompletionRequest,
    in_flight: Arc<AtomicUsize>,
    max_in_flight: Arc<AtomicUsize>,
    entered: bool,
}

impl Drop for YieldOnceFuture {
    fn drop(&mut self) {
        if self.entered {
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl Future for YieldOnceFuture {
    type Output = Result<AiCompletionResponse, PortError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if !self.entered {
            self.entered = true;
            let cur = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(cur, Ordering::SeqCst);
        }
        if !self.yielded {
            self.yielded = true;
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        self.entered = false;
        self.in_flight.fetch_sub(1, Ordering::SeqCst);

        let page_id = extract_target_page_id(&self.request.user_prompt);
        let fp = extract_fp(&self.request.user_prompt);
        let content = json!({
            "patch_kind": "topology",
            "patch_version": 1,
            "target_page_id": page_id,
            "base_topology_fingerprint": fp,
            "summary": format!("Synthesized {page_id}"),
            "source": { "actor": "ai", "request_id": self.request.request_id },
            "operations": [
                { "op": "add_container", "container": { "id": format!("cloud_{page_id}"), "kind": "aws_cloud", "label": "AWS Cloud" } },
                { "op": "add_node", "node": { "id": format!("s3_{page_id}"), "kind": "service", "label": "Amazon S3", "parent": format!("cloud_{page_id}") } }
            ]
        })
        .to_string();

        Poll::Ready(Ok(AiCompletionResponse {
            provider_id: "parallel-mock".to_string(),
            model_id: "mock-v1".to_string(),
            request_id: self.request.request_id.clone(),
            content,
            usage: TokenUsage {
                input_tokens: Some(50),
                output_tokens: Some(40),
                total_tokens: Some(90),
            },
        }))
    }
}

fn extract_target_page_id(prompt: &str) -> String {
    prompt
        .lines()
        .find_map(|l| l.strip_prefix("TARGET PAGE: "))
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or("page_1")
        .to_string()
}

fn extract_fp(prompt: &str) -> String {
    prompt
        .split("\"base_topology_fingerprint\":\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap_or("sha256:missing")
        .to_string()
}

impl AiProviderPort for YieldOncePageProvider {
    fn provider_id(&self) -> &str {
        "parallel-mock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        AiProviderCapabilities {
            provider_id: "parallel-mock".to_string(),
            model_id: "mock-v1".to_string(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: 256 * 1024,
            max_output_tokens: 16_384,
            network_state: NetworkState::LocalOnly,
            data_residency: "local".to_string(),
        }
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        _hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        if cancel.is_cancelled() {
            return Box::pin(async { Err(PortError::cancelled()) });
        }
        Box::pin(YieldOnceFuture {
            yielded: false,
            request,
            in_flight: Arc::clone(&self.in_flight),
            max_in_flight: Arc::clone(&self.max_in_flight),
            entered: false,
        })
    }
}

fn make_five_page_blueprint() -> ArchitectureBlueprint {
    let pages = (1..=5)
        .map(|i| PlannedPage {
            page_id: format!("page_{i}"),
            page_name: format!("Tier {i}"),
            tier_focus: "Storage".to_string(),
            section_indices: vec![0],
            estimated_services: vec!["s3".to_string()],
            shared_boundary_refs: Vec::new(),
        })
        .collect();
    let requirements = (1..=5)
        .map(|i| SpecRequirement {
            id: format!("REQ-{i}"),
            title: format!("Store tier {i}"),
            priority: RequirementPriority::Hard,
            section_hint: Some(0),
            expected_services: vec!["s3".to_string()],
            target_page_id: format!("page_{i}"),
        })
        .collect();
    ArchitectureBlueprint {
        project_summary: "5-page parallel synthesis test".to_string(),
        pages,
        requirements,
        cross_page_links: Vec::new(),
        source_sections: Vec::new(),
        assumptions: Vec::new(),
        ambiguities: Vec::new(),
        unknown_services: Vec::new(),
        blueprint_hash: String::new(),
    }
}

#[test]
fn planner_synthesizes_pages_with_bounded_parallelism_and_preserves_order() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let prompt = "# 1. Storage\nUse Amazon S3 buckets across 5 tiers.";
    let analysis = analyze_spec(prompt)?;
    let blueprint = make_five_page_blueprint();
    let config = SemanticHealConfig {
        spec_mode: LongSpecMode::MultiPage,
        ..SemanticHealConfig::default()
    };
    let budget = p2a_ai::healer::compute_effective_long_spec_budget(
        analysis.tier,
        config.max_output_tokens,
        false,
        &YieldOncePageProvider::new().capabilities(),
        &config.egress_policy,
        &config.admission_policy,
        None,
    );
    let mut tracker = MonotonicBudgetTracker::new(budget);
    let clock = FixedClock::new(10, 0);
    let provider = YieldOncePageProvider::new();

    let (doc, _warnings) = poll_to_completion(
        synthesize_blueprint_pages(PlannerInput {
            provider: &provider,
            registry: &registry,
            document_id: "doc_par",
            document_title: "Parallel Doc",
            prompt,
            analysis: &analysis,
            blueprint: &blueprint,
            config: &config,
            tracker: &mut tracker,
            clock: &clock,
            cancel: &NeverCancelled,
            progress: &NoopProgressSink,
        }),
        64,
    )??;

    let observed_max = provider.max_in_flight.load(Ordering::SeqCst);
    assert!(
        (2..=3).contains(&observed_max),
        "expected bounded 2..=3 concurrent pages in flight, observed max_in_flight={observed_max}"
    );
    assert_eq!(provider.in_flight.load(Ordering::SeqCst), 0);
    let page_ids: Vec<&str> = doc.pages.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        page_ids,
        vec!["page_1", "page_2", "page_3", "page_4", "page_5"]
    );
    assert_eq!(tracker.budget.cumulative_used_tokens, 5 * 90);
    let _ = LongSpecProvenance {
        source_digest: analysis.source_sha256,
        section_manifest_digest: "d".to_string(),
        prompt_contract_version: "1".to_string(),
        budget: tracker.budget,
        catalog_content_hash: registry.catalog().content_hash.clone(),
        ruleset_hash: "r".to_string(),
        used_fallback_single_page: false,
        cumulative_tokens: 450,
    };
    Ok(())
}

#[test]
fn planner_parallel_synthesis_respects_cancellation() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let prompt = "# 1. Storage\nUse Amazon S3.";
    let analysis = analyze_spec(prompt)?;
    let blueprint = make_five_page_blueprint();
    let config = SemanticHealConfig {
        spec_mode: LongSpecMode::MultiPage,
        ..SemanticHealConfig::default()
    };
    let provider = YieldOncePageProvider::new();
    let budget = p2a_ai::healer::compute_effective_long_spec_budget(
        analysis.tier,
        config.max_output_tokens,
        false,
        &provider.capabilities(),
        &config.egress_policy,
        &config.admission_policy,
        None,
    );
    let mut tracker = MonotonicBudgetTracker::new(budget);
    let clock = FixedClock::new(10, 0);
    let cancel = AtomicCancelFlag::new();
    cancel.cancel();

    let res = poll_to_completion(
        synthesize_blueprint_pages(PlannerInput {
            provider: &provider,
            registry: &registry,
            document_id: "doc_cancel",
            document_title: "Cancel Doc",
            prompt,
            analysis: &analysis,
            blueprint: &blueprint,
            config: &config,
            tracker: &mut tracker,
            clock: &clock,
            cancel: &cancel,
            progress: &NoopProgressSink,
        }),
        16,
    )?;
    assert!(matches!(res, Err(AiError::Cancelled)));
    Ok(())
}
