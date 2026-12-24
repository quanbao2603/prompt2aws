//! Regression tests for Long/UltraLong/Vision egress budget elevation, Vision Pass-2
//! effective budget consistency, and budget/deadline failure diagnostics (`budget-ai-core`).

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_ai::{
    ai_error_codes, analyze_spec, compute_effective_long_spec_budget, run_semantic_healing_request,
    AiEgressPolicy, AiError, AiProgressEvent, AiProgressStage, FnProgressSink,
    LongSpecAdmissionPolicy, NoopProgressSink, SemanticHealConfig, SemanticHealRequest,
    SemanticHealStatus, SpecTier, LONG_SPEC_DEFAULT_OUTPUT_TOKENS,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiImageAttachment,
    AiProviderCapabilities, AiProviderPort, BoxFuture, CancellationCheck, ClockPort, FixedClock,
    NetworkState, NeverCancelled, PortError, PortErrorCategory, TokenUsage,
};
use p2a_schema::{
    fingerprint_topology,
    layout::LayoutOverrides,
    model::{ArchitecturePage, DocumentMeta, FlowDirection, Topology},
    parse_yaml, AiSelection, ArchitectureDocument, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};
use p2a_validator::ValidatorOptions;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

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

fn default_caps(supports_vision: bool, max_output_tokens: u32) -> AiProviderCapabilities {
    AiProviderCapabilities {
        provider_id: "budget-mock".to_string(),
        model_id: "mock-model-1".to_string(),
        supports_structured_json: true,
        supports_vision,
        supports_tool_calls: false,
        supports_streaming: false,
        max_context_bytes: 256 * 1024,
        max_output_tokens,
        network_state: NetworkState::LocalOnly,
        data_residency: "local-test".to_string(),
    }
}

fn make_long_tier_prompt() -> Result<String, Box<dyn std::error::Error>> {
    let prompt = format!(
        "# 1. Edge\n{}\n# 2. Compute\n{}\n# 3. Data\n{}",
        "Amazon CloudFront distribution with AWS WAF and Route 53 failover. ".repeat(16),
        "Amazon ECS Fargate microservices behind Application Load Balancer. ".repeat(16),
        "Amazon RDS PostgreSQL Multi-AZ and Amazon S3 artifact storage. ".repeat(16),
    );
    let analysis = analyze_spec(&prompt)?;
    if analysis.tier != SpecTier::Long {
        return Err(format!("expected Long tier, got {:?}", analysis.tier).into());
    }
    Ok(prompt)
}

#[derive(Clone)]
struct ScriptStep {
    content: String,
    usage: TokenUsage,
    on_call: Option<Arc<dyn Fn() + Send + Sync>>,
}

struct BudgetTestProvider {
    steps: Mutex<VecDeque<ScriptStep>>,
    seen_request_ids: Mutex<Vec<String>>,
    supports_vision: bool,
    max_output_tokens: u32,
}

impl BudgetTestProvider {
    fn new(steps: Vec<ScriptStep>, supports_vision: bool, max_output_tokens: u32) -> Self {
        Self {
            steps: Mutex::new(VecDeque::from(steps)),
            seen_request_ids: Mutex::new(Vec::new()),
            supports_vision,
            max_output_tokens,
        }
    }

    fn request_ids(&self) -> Vec<String> {
        self.seen_request_ids
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

impl AiProviderPort for BudgetTestProvider {
    fn provider_id(&self) -> &str {
        "budget-mock"
    }

    fn capabilities(&self) -> AiProviderCapabilities {
        default_caps(self.supports_vision, self.max_output_tokens)
    }

    fn complete<'a>(
        &'a self,
        request: AiCompletionRequest,
        _hooks: AiExecutionHooks,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(PortError::cancelled());
            }
            if let Ok(mut g) = self.seen_request_ids.lock() {
                g.push(request.request_id.clone());
            }
            let step = self
                .steps
                .lock()
                .ok()
                .and_then(|mut q| q.pop_front())
                .ok_or_else(|| {
                    PortError::new(
                        "BUDGET_TEST_NO_STEP",
                        PortErrorCategory::Internal,
                        "no scripted step left",
                        false,
                    )
                })?;
            if let Some(cb) = step.on_call.as_ref() {
                cb();
            }
            Ok(AiCompletionResponse {
                provider_id: "budget-mock".to_string(),
                model_id: "mock-model-1".to_string(),
                request_id: request.request_id,
                content: step.content,
                usage: step.usage,
            })
        })
    }
}

fn token_usage(total: u32) -> TokenUsage {
    let input = total.saturating_mul(4) / 5;
    let output = total.saturating_sub(input);
    TokenUsage {
        input_tokens: Some(input),
        output_tokens: Some(output),
        total_tokens: Some(total),
    }
}

fn valid_add_sns_patch(base_fp: &str) -> String {
    serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Add SNS notification topic",
        "source": { "actor": "ai", "request_id": "budget-test" },
        "operations": [{
            "op": "add_node",
            "node": {
                "id": "n_sns_budget_ok",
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
    .to_string()
}

fn missing_parent_patch(
    base_fp: &str,
    node_id: &str,
    missing_parent: &str,
    extra_node: Option<(&str, &str)>,
) -> String {
    let mut ops = vec![serde_json::json!({
        "op": "add_node",
        "node": {
            "id": node_id,
            "kind": "service",
            "label": "Broken Service",
            "parent": missing_parent,
            "catalog_ref": {
                "catalog_id": "aws-official",
                "entry_id": "service:application-integration:amazon-simple-notification-service",
                "kind": "service",
                "category": "application-integration",
                "slug": "amazon-simple-notification-service"
            }
        }
    })];
    if let Some((extra_id, extra_parent)) = extra_node {
        ops.push(serde_json::json!({
            "op": "add_node",
            "node": {
                "id": extra_id,
                "kind": "service",
                "label": "Second Broken Service",
                "parent": extra_parent,
                "catalog_ref": {
                    "catalog_id": "aws-official",
                    "entry_id": "service:application-integration:amazon-simple-notification-service",
                    "kind": "service",
                    "category": "application-integration",
                    "slug": "amazon-simple-notification-service"
                }
            }
        }));
    }
    serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Broken parent patch",
        "source": { "actor": "ai", "request_id": "budget-test-fail" },
        "operations": ops
    })
    .to_string()
}

#[test]
fn compute_effective_long_spec_budget_upgrades_defaults_and_preserves_overrides() {
    let default_egress = AiEgressPolicy::default();
    let long_egress = AiEgressPolicy::for_long_spec();
    assert_eq!(default_egress.max_total_tokens, 32_768);
    assert_eq!(long_egress.max_total_tokens, 65_536);

    let caps = default_caps(true, 32_768);
    let admission = LongSpecAdmissionPolicy::default();

    // Standard without images keeps 32_768.
    let std_no_img = compute_effective_long_spec_budget(
        SpecTier::Standard,
        4096,
        false,
        &caps,
        &default_egress,
        &admission,
        None,
    );
    assert_eq!(std_no_img.max_total_tokens, 32_768);
    assert_eq!(std_no_img.effective_output_tokens, 4096);

    // Long, UltraLong, and has_images elevate default 32_768 -> 65_536.
    for (tier, has_images, label) in [
        (SpecTier::Long, false, "Long"),
        (SpecTier::UltraLong, false, "UltraLong"),
        (SpecTier::Standard, true, "Standard+Vision"),
        (SpecTier::Long, true, "Long+Vision"),
    ] {
        let b = compute_effective_long_spec_budget(
            tier,
            4096,
            has_images,
            &caps,
            &default_egress,
            &admission,
            None,
        );
        assert_eq!(
            b.max_total_tokens, 65_536,
            "{label} should elevate to 65_536"
        );
        assert_eq!(
            b.effective_output_tokens, LONG_SPEC_DEFAULT_OUTPUT_TOKENS,
            "{label} should elevate output tokens"
        );
    }

    // Explicit non-default tight budgets (including 100, 180, 500, 1_500, 16_384) and 0 are preserved.
    for explicit in [0u32, 100, 180, 500, 1_500, 16_384] {
        let custom_egress = AiEgressPolicy {
            max_total_tokens: explicit,
            ..default_egress.clone()
        };
        for (tier, has_images) in [
            (SpecTier::Standard, false),
            (SpecTier::Standard, true),
            (SpecTier::Long, false),
            (SpecTier::UltraLong, false),
        ] {
            let b = compute_effective_long_spec_budget(
                tier,
                4096,
                has_images,
                &caps,
                &custom_egress,
                &admission,
                None,
            );
            assert_eq!(
                b.max_total_tokens, explicit,
                "explicit budget {explicit} must be preserved for ({tier:?}, has_images={has_images})"
            );
        }
    }

    // Admission ceiling clamps elevated 65_536 budget.
    for ceiling in [40_000u32, 20_000u32] {
        let tight_admission = LongSpecAdmissionPolicy {
            max_total_tokens_ceiling: ceiling,
            ..admission.clone()
        };
        let b_long = compute_effective_long_spec_budget(
            SpecTier::Long,
            4096,
            false,
            &caps,
            &default_egress,
            &tight_admission,
            None,
        );
        assert_eq!(b_long.max_total_tokens, ceiling);

        let b_vision = compute_effective_long_spec_budget(
            SpecTier::Standard,
            4096,
            true,
            &caps,
            &default_egress,
            &tight_admission,
            None,
        );
        assert_eq!(b_vision.max_total_tokens, ceiling);
    }
}

#[test]
fn long_spec_default_config_completes_round3_above_32768_within_65536() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let doc = parse_yaml(GOLDEN_AWS)?;
    let base_fp = fingerprint_topology(&doc)?;
    let long_prompt = make_long_tier_prompt()?;

    let r1_bad = "not valid wire json".to_string();
    let r2_bad = missing_parent_patch(&base_fp, "bad_r2", "missing_vpc", None);
    let r3_ok = valid_add_sns_patch(&base_fp);

    let provider = BudgetTestProvider::new(
        vec![
            ScriptStep {
                content: r1_bad,
                usage: token_usage(18_033),
                on_call: None,
            },
            ScriptStep {
                content: r2_bad,
                usage: token_usage(18_033), // cumulative = 36_066 >= 32_768
                on_call: None,
            },
            ScriptStep {
                content: r3_ok,
                usage: token_usage(12_000), // cumulative = 48_066 <= 65_536
                on_call: None,
            },
        ],
        false,
        16_384,
    );

    let cfg = SemanticHealConfig::default();
    assert_eq!(cfg.egress_policy.max_total_tokens, 32_768);
    assert_eq!(cfg.max_heal_rounds, 3);

    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: &long_prompt,
        selection: AiSelection::default(),
        request_id: "req-long-r3",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future remained pending")??;

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome.rounds_used, 3);
    assert_eq!(outcome.cumulative_tokens, 48_066);
    assert_eq!(outcome.traces.len(), 3);
    assert_eq!(
        provider.request_ids(),
        vec!["req-long-r3-r1", "req-long-r3-r2", "req-long-r3-r3"]
    );
    Ok(())
}

#[test]
fn budget_exceeded_diagnostic_includes_redacted_prior_failure_at_round2_and_round3() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let doc = parse_yaml(GOLDEN_AWS)?;
    let base_fp = fingerprint_topology(&doc)?;

    // Case A: round_2 exhaustion with tight explicit budget (18_000), preserving code, prefix,
    // prior failure code/reason, (+1 more), whitespace normalization, and secret redaction.
    let bad_secret_patch = missing_parent_patch(
        &base_fp,
        "AKIAIOSFODNN7EXAMPLE",
        "sk-test-secret-1234567890abcdef",
        Some(("second_node", "missing_parent_2")),
    );
    let provider_r2 = BudgetTestProvider::new(
        vec![ScriptStep {
            content: bad_secret_patch.clone(),
            usage: token_usage(18_033),
            on_call: None,
        }],
        false,
        16_384,
    );
    let cfg_r2 = SemanticHealConfig {
        max_heal_rounds: 3,
        egress_policy: AiEgressPolicy {
            max_total_tokens: 18_000,
            ..Default::default()
        },
        ..Default::default()
    };

    let err_r2 = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_r2,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: "Add alerts",
        selection: AiSelection::default(),
        request_id: "req-diag-r2",
        config: &cfg_r2,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future remained pending")?
    .err()
    .ok_or("expected AI_BUDGET_EXCEEDED at round_2")?;

    assert_eq!(err_r2.code(), ai_error_codes::BUDGET_EXCEEDED);
    let AiError::InvalidInput {
        message: msg_r2, ..
    } = &err_r2
    else {
        return Err(format!("expected InvalidInput, got {err_r2:?}").into());
    };
    assert!(
        msg_r2.starts_with(
            "cumulative AI token budget exhausted at stage 'round_2' (18033 >= 18000)"
        ),
        "unexpected prefix: {msg_r2}"
    );
    assert!(
        msg_r2.contains("; last failure (round 1, ValidationFailed): [SCHEMA_MISSING_PARENT] "),
        "missing round failure context: {msg_r2}"
    );
    assert!(msg_r2.contains("(+1 more)"), "missing (+1 more): {msg_r2}");
    assert!(
        !msg_r2.contains("AKIAIOSFODNN7EXAMPLE"),
        "AKIA secret leaked: {msg_r2}"
    );
    assert!(
        !msg_r2.contains("sk-test-secret-1234567890abcdef"),
        "sk- secret leaked: {msg_r2}"
    );
    assert!(
        msg_r2.contains("[REDACTED]"),
        "expected [REDACTED] marker: {msg_r2}"
    );
    assert!(
        !msg_r2.contains('\n'),
        "newline leaked into diagnostic: {msg_r2}"
    );

    // Case B: round_3 exhaustion on Long spec with default SemanticHealConfig (65_536 limit),
    // verifying secret redaction, Unicode safe 220-char truncation, and whitespace collapsing.
    let long_prompt = make_long_tier_prompt()?;
    let long_unicode_parent = format!(
        "sk-test-secret-998877665544332211\n   Hệ_thống_kiến_trúc_mạng_{}",
        "đ".repeat(240)
    );
    let r2_long_secret_patch =
        missing_parent_patch(&base_fp, "AKIAIOSFODNN7EXAMPLE", &long_unicode_parent, None);
    let events: Arc<Mutex<Vec<AiProgressEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_c = Arc::clone(&events);
    let sink = FnProgressSink(move |ev| {
        if let Ok(mut g) = events_c.lock() {
            g.push(ev);
        }
    });
    let provider_r3 = BudgetTestProvider::new(
        vec![
            ScriptStep {
                content: "not json".to_string(),
                usage: token_usage(33_000),
                on_call: None,
            },
            ScriptStep {
                content: r2_long_secret_patch,
                usage: token_usage(33_000), // cumulative = 66_000 >= 65_536
                on_call: None,
            },
        ],
        false,
        16_384,
    );

    let err_r3 = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_r3,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: &long_prompt,
        selection: AiSelection::default(),
        request_id: "req-diag-r3",
        config: &SemanticHealConfig::default(),
        cancel: &NeverCancelled,
        progress: &sink,
    }))
    .ok_or("future remained pending")?
    .err()
    .ok_or("expected AI_BUDGET_EXCEEDED at round_3")?;

    assert_eq!(err_r3.code(), ai_error_codes::BUDGET_EXCEEDED);
    let AiError::InvalidInput {
        message: msg_r3, ..
    } = &err_r3
    else {
        return Err(format!("expected InvalidInput, got {err_r3:?}").into());
    };
    assert!(
        msg_r3.starts_with(
            "cumulative AI token budget exhausted at stage 'round_3' (66000 >= 65536)"
        ),
        "unexpected prefix: {msg_r3}"
    );
    assert!(
        msg_r3.contains("; last failure (round 2, ValidationFailed): [SCHEMA_MISSING_PARENT] "),
        "missing round 2 failure context: {msg_r3}"
    );
    assert!(
        msg_r3.ends_with("..."),
        "expected 220-char truncation ellipsis: {msg_r3}"
    );
    assert!(
        !msg_r3.contains("AKIAIOSFODNN7EXAMPLE"),
        "AKIA secret leaked: {msg_r3}"
    );
    assert!(
        !msg_r3.contains("sk-test-secret-998877665544332211"),
        "sk- secret leaked: {msg_r3}"
    );
    assert!(
        !msg_r3.contains('\n'),
        "newline leaked into diagnostic: {msg_r3}"
    );
    assert!(
        !msg_r3.contains("  "),
        "double spaces not collapsed: {msg_r3}"
    );

    // Failed progress event also carries the redacted diagnostic suffix.
    let failed_msg = events
        .lock()
        .map_err(|_| "lock poisoned")?
        .iter()
        .find(|ev| ev.stage == AiProgressStage::Failed)
        .map(|ev| ev.message.clone())
        .ok_or("missing Failed progress event")?;
    assert!(failed_msg.contains("last failure (round 2, ValidationFailed)"));
    assert!(!failed_msg.contains("AKIAIOSFODNN7EXAMPLE"));
    Ok(())
}

#[test]
fn deadline_exceeded_diagnostic_enriches_only_when_prior_failure_exists() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let doc = parse_yaml(GOLDEN_AWS)?;
    let base_fp = fingerprint_topology(&doc)?;

    // 1. Round 1 post_provider deadline exceeded with empty feedback_errors -> message unchanged.
    let clock_r1 = Arc::new(FixedClock::zero());
    let clock_r1_cb = Arc::clone(&clock_r1);
    let provider_r1 = BudgetTestProvider::new(
        vec![ScriptStep {
            content: "not json".to_string(),
            usage: token_usage(100),
            on_call: Some(Arc::new(move || {
                clock_r1_cb.set_monotonic_ms(600);
            })),
        }],
        false,
        4096,
    );
    let clock_r1_port: Arc<dyn ClockPort> = clock_r1;
    let cfg_r1 = SemanticHealConfig {
        deadline_ms: Some(500),
        clock: Some(clock_r1_port),
        ..Default::default()
    };
    let err_r1 = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_r1,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: "Add alerts",
        selection: AiSelection::default(),
        request_id: "req-dl-r1",
        config: &cfg_r1,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future remained pending")?
    .err()
    .ok_or("expected AI_DEADLINE_EXCEEDED in round 1")?;
    assert_eq!(err_r1.code(), ai_error_codes::DEADLINE_EXCEEDED);
    assert!(
        !err_r1.to_string().contains("last failure"),
        "round 1 has no prior failure so suffix must not be appended: {err_r1}"
    );

    // 2. Round 2 post_provider deadline exceeded after Round 1 failure -> enriches with redacted Round 1 failure.
    let clock_r2 = Arc::new(FixedClock::zero());
    let clock_r2_cb = Arc::clone(&clock_r2);
    let r1_secret_fail = missing_parent_patch(&base_fp, "AKIAIOSFODNN7EXAMPLE", "bad_parent", None);
    let provider_r2 = BudgetTestProvider::new(
        vec![
            ScriptStep {
                content: r1_secret_fail,
                usage: token_usage(100),
                on_call: None,
            },
            ScriptStep {
                content: valid_add_sns_patch(&base_fp),
                usage: token_usage(100),
                on_call: Some(Arc::new(move || {
                    clock_r2_cb.set_monotonic_ms(600);
                })),
            },
        ],
        false,
        4096,
    );
    let clock_r2_port: Arc<dyn ClockPort> = clock_r2;
    let cfg_r2 = SemanticHealConfig {
        deadline_ms: Some(500),
        clock: Some(clock_r2_port),
        ..Default::default()
    };
    let err_r2 = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_r2,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: "Add alerts",
        selection: AiSelection::default(),
        request_id: "req-dl-r2",
        config: &cfg_r2,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future remained pending")?
    .err()
    .ok_or("expected AI_DEADLINE_EXCEEDED at round 2 post_provider")?;

    assert_eq!(err_r2.code(), ai_error_codes::DEADLINE_EXCEEDED);
    let AiError::InvalidInput {
        message: msg_dl, ..
    } = &err_r2
    else {
        return Err(format!("expected InvalidInput, got {err_r2:?}").into());
    };
    assert!(msg_dl.starts_with("AI deadline exceeded at stage 'post_provider'"));
    assert!(msg_dl.contains("; last failure (round 1, ValidationFailed): [SCHEMA_MISSING_PARENT] "));
    assert!(!msg_dl.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(msg_dl.contains("[REDACTED]"));
    Ok(())
}

#[test]
fn vision_pass2_uses_elevated_effective_budget_when_egress_is_default() -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let empty_doc = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: "vis_elevated_doc".to_string(),
            title: "Vision Elevated Budget".to_string(),
            description: None,
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![ArchitecturePage {
            id: "page_main".to_string(),
            name: "Main".to_string(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology::default(),
            layout_overrides: LayoutOverrides::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: Default::default(),
    };
    let base_fp = fingerprint_topology(&empty_doc)?;

    let pass1_patch = serde_json::json!({
        "patch_kind": "topology",
        "patch_version": 1,
        "target_page_id": "page_main",
        "base_topology_fingerprint": base_fp,
        "summary": "Vision pass 1 with isolated ECR",
        "source": { "actor": "ai", "request_id": "vis-elev-1" },
        "operations": [
            { "op": "add_container", "container": { "id": "aws_cloud", "kind": "aws_cloud", "label": "AWS Cloud" } },
            { "op": "add_node", "node": { "id": "users", "kind": "actor", "label": "Users" } },
            { "op": "add_node", "node": { "id": "cloudfront", "kind": "service", "label": "Amazon CloudFront", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "s3_web", "kind": "service", "label": "Amazon S3", "parent": "aws_cloud" } },
            { "op": "add_node", "node": { "id": "ecr_isolated", "kind": "service", "label": "Amazon Elastic Container Registry", "parent": "aws_cloud" } },
            { "op": "add_edge", "edge": { "id": "e_users_cf", "from": "users", "to": "cloudfront", "direction": "one_way" } },
            { "op": "add_edge", "edge": { "id": "e_cf_s3", "from": "cloudfront", "to": "s3_web", "direction": "one_way" } }
        ]
    })
    .to_string();

    struct VisionPass2Provider {
        pass1_patch: String,
        calls: Mutex<usize>,
    }
    impl AiProviderPort for VisionPass2Provider {
        fn provider_id(&self) -> &str {
            "vision-elev-mock"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            default_caps(true, 16_384)
        }
        fn complete<'a>(
            &'a self,
            request: AiCompletionRequest,
            _hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            Box::pin(async move {
                let idx = {
                    let mut g = self.calls.lock().map_err(|_| {
                        PortError::new("LOCK", PortErrorCategory::Internal, "poisoned", false)
                    })?;
                    let cur = *g;
                    *g += 1;
                    cur
                };
                if idx == 0 {
                    Ok(AiCompletionResponse {
                        provider_id: "vision-elev-mock".to_string(),
                        model_id: "mock-model-1".to_string(),
                        request_id: request.request_id,
                        content: self.pass1_patch.clone(),
                        // 35_000 >= raw default 32_768, but < elevated effective budget 65_536!
                        usage: token_usage(35_000),
                    })
                } else {
                    let marker = "WIRE CONTEXT (JSON):\n";
                    let wire_str = request.user_prompt.split(marker).nth(1).unwrap_or("{}");
                    let wire_val: serde_json::Value =
                        serde_json::from_str(wire_str).unwrap_or_default();
                    let cand_fp = wire_val["base_topology_fingerprint"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    let pass2 = serde_json::json!({
                        "patch_kind": "topology",
                        "patch_version": 1,
                        "target_page_id": "page_main",
                        "base_topology_fingerprint": cand_fp,
                        "summary": "Connect CloudFront to ECR",
                        "source": { "actor": "ai", "request_id": "vis-elev-2" },
                        "operations": [
                            { "op": "add_edge", "edge": { "id": "e_cf_ecr", "from": "cloudfront", "to": "ecr_isolated", "direction": "one_way" } }
                        ]
                    })
                    .to_string();
                    Ok(AiCompletionResponse {
                        provider_id: "vision-elev-mock".to_string(),
                        model_id: "mock-model-1".to_string(),
                        request_id: request.request_id,
                        content: pass2,
                        usage: token_usage(5_000),
                    })
                }
            })
        }
    }

    let valid_img = AiImageAttachment {
        mime_type: "image/png".to_string(),
        base64_data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_string(),
    };
    let cfg = SemanticHealConfig {
        image_attachments: vec![valid_img],
        validator_options: ValidatorOptions {
            strict_aws: true,
            ..Default::default()
        },
        ..Default::default() // raw egress_policy.max_total_tokens == 32_768
    };
    let provider = VisionPass2Provider {
        pass1_patch,
        calls: Mutex::new(0),
    };

    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider,
        registry: &registry,
        base_doc: &empty_doc,
        page_id: "page_main",
        user_prompt: "Reconstruct diagram",
        selection: AiSelection::default(),
        request_id: "vis-elev",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future remained pending")??;

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(
        outcome.rounds_used, 2,
        "Pass 2 must execute under elevated 65_536 budget"
    );
    assert_eq!(outcome.cumulative_tokens, 40_000);
    assert_eq!(*provider.calls.lock().map_err(|_| "lock poisoned")?, 2);
    Ok(())
}

#[test]
fn unbounded_tokens_policy_allows_above_65536_across_rounds_while_keeping_round_and_deadline_bounds(
) -> TestResult {
    let policy = AiEgressPolicy::unbounded_tokens();
    assert_eq!(policy.max_total_tokens, 0);

    let registry = CatalogRegistry::from_embedded()?;
    let doc = parse_yaml(GOLDEN_AWS)?;
    let base_fp = fingerprint_topology(&doc)?;
    let prompt = make_long_tier_prompt()?;

    let computed = compute_effective_long_spec_budget(
        SpecTier::Long,
        4096,
        false,
        &default_caps(false, 16_384),
        &policy,
        &LongSpecAdmissionPolicy::default(),
        None,
    );
    assert_eq!(computed.max_total_tokens, 0);

    // Round 1 + Round 2 burn 35_000 each (70_000 > 65_536) and fail wire parse; Round 3 still runs.
    let provider = BudgetTestProvider::new(
        vec![
            ScriptStep {
                content: "not-json".to_string(),
                usage: token_usage(35_000),
                on_call: None,
            },
            ScriptStep {
                content: "still-not-json".to_string(),
                usage: token_usage(35_000),
                on_call: None,
            },
            ScriptStep {
                content: valid_add_sns_patch(&base_fp),
                usage: token_usage(2_000),
                on_call: None,
            },
        ],
        false,
        16_384,
    );
    let cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        egress_policy: policy.clone(),
        clock: Some(Arc::new(FixedClock::zero())),
        ..Default::default()
    };

    let outcome = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: &prompt,
        selection: AiSelection::default(),
        request_id: "req-unbounded",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future remained pending")??;

    assert_eq!(outcome.status, SemanticHealStatus::ReadyForApproval);
    assert_eq!(outcome.rounds_used, 3);
    assert_eq!(outcome.cumulative_tokens, 72_000);
    assert_eq!(
        provider.request_ids(),
        vec!["req-unbounded-r1", "req-unbounded-r2", "req-unbounded-r3"]
    );

    // Still bounded by max_heal_rounds when all rounds fail, and by deadline_ms.
    let failing = BudgetTestProvider::new(
        vec![
            ScriptStep {
                content: "bad-1".to_string(),
                usage: token_usage(40_000),
                on_call: None,
            },
            ScriptStep {
                content: "bad-2".to_string(),
                usage: token_usage(40_000),
                on_call: None,
            },
        ],
        false,
        16_384,
    );
    let capped_rounds = SemanticHealConfig {
        max_heal_rounds: 2,
        egress_policy: policy.clone(),
        clock: Some(Arc::new(FixedClock::zero())),
        ..Default::default()
    };
    let round_limited = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &failing,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: &prompt,
        selection: AiSelection::default(),
        request_id: "req-unbounded-rounds",
        config: &capped_rounds,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future remained pending")??;
    assert_eq!(round_limited.status, SemanticHealStatus::ValidationFailed);
    assert_eq!(round_limited.rounds_used, 2);

    let dl_clock = Arc::new(FixedClock::zero());
    let dl_clock_cb = Arc::clone(&dl_clock);
    let deadline_provider = BudgetTestProvider::new(
        vec![
            ScriptStep {
                content: "bad-1".to_string(),
                usage: token_usage(40_000),
                on_call: Some(Arc::new(move || {
                    dl_clock_cb.set_monotonic_ms(1_000);
                })),
            },
            ScriptStep {
                content: valid_add_sns_patch(&base_fp),
                usage: token_usage(1_000),
                on_call: None,
            },
        ],
        false,
        16_384,
    );
    let dl_clock_port: Arc<dyn ClockPort> = dl_clock;
    let deadline_cfg = SemanticHealConfig {
        max_heal_rounds: 3,
        egress_policy: policy,
        deadline_ms: Some(500),
        clock: Some(dl_clock_port),
        ..Default::default()
    };
    let deadline_err = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &deadline_provider,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: &prompt,
        selection: AiSelection::default(),
        request_id: "req-unbounded-deadline",
        config: &deadline_cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future remained pending")?
    .err()
    .ok_or("expected deadline error")?;
    assert_eq!(deadline_err.code(), ai_error_codes::DEADLINE_EXCEEDED);
    Ok(())
}

#[test]
fn clock_port_measures_run_relative_elapsed_and_none_fallback_never_trips_tight_deadline(
) -> TestResult {
    let registry = CatalogRegistry::from_embedded()?;
    let doc = parse_yaml(GOLDEN_AWS)?;
    let base_fp = fingerprint_topology(&doc)?;

    // 1. clock: None falls back to pure FixedClock::zero() so even deadline_ms = 1 does not trip falsely.
    let provider_none = BudgetTestProvider::new(
        vec![ScriptStep {
            content: valid_add_sns_patch(&base_fp),
            usage: token_usage(100),
            on_call: None,
        }],
        false,
        4096,
    );
    let cfg_none = SemanticHealConfig {
        deadline_ms: Some(1),
        clock: None,
        ..Default::default()
    };
    let ok_none = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_none,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: "Add SNS",
        selection: AiSelection::default(),
        request_id: "req-clock-none",
        config: &cfg_none,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future remained pending")??;
    assert_eq!(ok_none.status, SemanticHealStatus::ReadyForApproval);

    // 2. ClockPort starting at a non-zero monotonic offset (e.g. 50_000 ms uptime) tracks run-relative elapsed ms.
    let uptime_clock = Arc::new(FixedClock::new(50_000, 1_700_000_000));
    let uptime_clock_r1 = Arc::clone(&uptime_clock);
    let uptime_clock_r2 = Arc::clone(&uptime_clock);
    let provider_offset = BudgetTestProvider::new(
        vec![
            ScriptStep {
                content: "not json".to_string(),
                usage: token_usage(100),
                on_call: Some(Arc::new(move || {
                    uptime_clock_r1.advance_ms(200);
                })),
            },
            ScriptStep {
                content: valid_add_sns_patch(&base_fp),
                usage: token_usage(100),
                on_call: Some(Arc::new(move || {
                    // Total run elapsed becomes 200 + 350 = 550ms >= 500ms.
                    uptime_clock_r2.advance_ms(350);
                })),
            },
        ],
        false,
        4096,
    );
    let uptime_clock_port: Arc<dyn ClockPort> = uptime_clock;
    let cfg_offset = SemanticHealConfig {
        max_heal_rounds: 3,
        deadline_ms: Some(500),
        clock: Some(uptime_clock_port),
        ..Default::default()
    };
    let offset_err = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &provider_offset,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: "Add SNS",
        selection: AiSelection::default(),
        request_id: "req-clock-offset",
        config: &cfg_offset,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future remained pending")?
    .err()
    .ok_or("expected run-relative deadline exceeded after 550ms")?;
    assert_eq!(offset_err.code(), ai_error_codes::DEADLINE_EXCEEDED);
    assert!(
        offset_err.to_string().contains("550ms >= 500ms"),
        "expected run-relative elapsed 550ms (not raw 50_550ms), got: {offset_err}"
    );
    Ok(())
}
